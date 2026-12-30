//! BOOK-V14-05C: aggregate co-reading from verified, public Basic completions.
//! The cache contains only ranked book IDs, never a reader's history or identity.
use super::PgShowcases;
use crate::domain::{SearchBook, SearchError};
use sqlx::PgPool;
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::Semaphore;

const MAX_KEYS: usize = 256;
const RETRY: Duration = Duration::from_secs(600);
const MAX_AGE: Duration = Duration::from_secs(1200);
const ADMISSION_INTERVAL: Duration = Duration::from_secs(10);

/// One reader per pair. Require at least five distinct shared readers.
/// Rank by a smoothed lift proxy within the bounded seed sample, penalizing
/// universally popular titles. No order dependence, paid/adult/private facts,
/// or exposure from a small group. All windows use the DB clock.
const CO_READ_SQL: &str = concat!(
    "WITH seed_readers AS MATERIALIZED (
       SELECT c.user_id, MAX(c.completed_at) AS recent
",
    verified_free_reader_source!(
        "c.book_id=$1 AND c.completed_at>=now()-interval '30 days'",
        "c.user_id IS DISTINCT FROM valid.owner_user_id"
    ),
    "GROUP BY c.user_id ORDER BY recent DESC,c.user_id LIMIT 256
     ), pairs AS MATERIALIZED (
       SELECT c.book_id,COUNT(DISTINCT c.user_id) AS shared
",
    verified_free_reader_source!(
        "c.book_id<>$1 AND c.completed_at>=now()-interval '30 days'
         AND c.user_id IN (SELECT user_id FROM seed_readers)",
        "c.user_id IS DISTINCT FROM valid.owner_user_id"
    ),
    "GROUP BY c.book_id HAVING COUNT(DISTINCT c.user_id)>=5
       ORDER BY shared DESC,c.book_id DESC LIMIT 128
     ), popularity AS (
       SELECT c.book_id,COUNT(DISTINCT c.user_id) AS readers
",
    verified_free_reader_source!(
        "c.completed_at>=now()-interval '30 days'
         AND c.book_id IN (SELECT book_id FROM pairs)",
        "c.user_id IS DISTINCT FROM valid.owner_user_id"
    ),
    "GROUP BY c.book_id
     )
     SELECT p.book_id FROM pairs p JOIN popularity pop USING(book_id)
     ORDER BY (p.shared::double precision/(pop.readers+10))
              *(p.shared::double precision/(p.shared+5)) DESC,
              p.shared DESC,p.book_id DESC LIMIT 48"
);

struct Entry {
    attempted: Instant,
    ids: Option<(Instant, Arc<Vec<u64>>)>,
}

#[derive(Default)]
struct State {
    entries: HashMap<u64, Entry>,
    next_admission: Option<Instant>,
}

impl State {
    fn current(&self, seed: u64, now: Instant) -> Option<Arc<Vec<u64>>> {
        let (published, ids) = self.entries.get(&seed)?.ids.as_ref()?;
        (now.saturating_duration_since(*published) < MAX_AGE).then(|| ids.clone())
    }

    fn eligible(&self, seed: u64, now: Instant) -> bool {
        !self.next_admission.is_some_and(|next| now < next)
            && !self
                .entries
                .get(&seed)
                .is_some_and(|entry| now.saturating_duration_since(entry.attempted) < RETRY)
    }

    fn reserve(&mut self, seed: u64, now: Instant) {
        if self.entries.len() >= MAX_KEYS
            && !self.entries.contains_key(&seed)
            && let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.attempted)
                .map(|(&id, _)| id)
        {
            self.entries.remove(&oldest);
        }
        let entry = self.entries.entry(seed).or_insert(Entry {
            attempted: now,
            ids: None,
        });
        entry.attempted = now;
        self.next_admission = Some(now + ADMISSION_INTERVAL);
    }

    fn complete(&mut self, seed: u64, reservation: Instant, ids: Option<Vec<u64>>) {
        if let Some(entry) = self.entries.get_mut(&seed)
            && entry.attempted == reservation
        {
            // An error removes the optional shelf, not the book page.
            entry.ids = ids.map(|ids| (Instant::now(), Arc::new(ids)));
        }
    }
}

#[derive(Clone)]
pub struct CoReadCache {
    store: PgShowcases,
    state: Arc<Mutex<State>>,
    permit: Arc<Semaphore>,
}

impl CoReadCache {
    pub fn new(pool: PgPool) -> Self {
        Self {
            store: PgShowcases::new(pool),
            state: Arc::new(Mutex::new(State::default())),
            permit: Arc::new(Semaphore::new(1)),
        }
    }

    /// The cold request does not wait for the aggregation. Reapply the same
    /// live Book ACL and reader exclusions as existing public rank shelves.
    pub async fn cards(
        &self,
        digest: Option<[u8; 32]>,
        seed: u64,
    ) -> Result<Vec<SearchBook>, SearchError> {
        if seed == 0 || i64::try_from(seed).is_err() {
            return Err(SearchError::Invalid);
        }
        let Some(ids) = self.snapshot(seed) else {
            return Ok(Vec::new());
        };
        self.store
            .clone()
            .with_session_digest(digest)
            .live_ranked_public(&ids, 6)
            .await
    }

    fn snapshot(&self, seed: u64) -> Option<Arc<Vec<u64>>> {
        let mut state = self.state.try_lock().ok()?;
        let now = Instant::now();
        let current = state.current(seed, now);
        if state.eligible(seed, now)
            && let Ok(permit) = self.permit.clone().try_acquire_owned()
        {
            state.reserve(seed, now);
            let cache = self.clone();
            drop(state);
            drop(tokio::spawn(async move {
                let ids =
                    tokio::time::timeout(Duration::from_secs(2), cache.store.co_read_rank(seed))
                        .await
                        .ok()
                        .and_then(Result::ok);
                if let Ok(mut state) = cache.state.lock() {
                    state.complete(seed, now, ids);
                }
                drop(permit);
            }));
        }
        current
    }
}

impl PgShowcases {
    async fn co_read_rank(&self, seed: u64) -> Result<Vec<u64>, SearchError> {
        let seed = i64::try_from(seed).map_err(|_| SearchError::Invalid)?;
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| SearchError::Unavailable)?;
        sqlx::query("SET TRANSACTION READ ONLY")
            .execute(&mut *tx)
            .await
            .map_err(|_| SearchError::Unavailable)?;
        sqlx::query("SET LOCAL statement_timeout='1500ms'")
            .execute(&mut *tx)
            .await
            .map_err(|_| SearchError::Unavailable)?;
        sqlx::query("SET LOCAL lock_timeout='75ms'")
            .execute(&mut *tx)
            .await
            .map_err(|_| SearchError::Unavailable)?;
        let ids: Vec<i64> = sqlx::query_scalar(CO_READ_SQL)
            .bind(seed)
            .fetch_all(&mut *tx)
            .await
            .map_err(|_| SearchError::Unavailable)?;
        tx.commit().await.map_err(|_| SearchError::Unavailable)?;
        ids.into_iter()
            .map(|id| u64::try_from(id).map_err(|_| SearchError::Unavailable))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cache_bounds_keys_and_throttles_cold_refreshes() {
        let now = Instant::now();
        let mut state = State::default();
        for seed in 1..=512 {
            let time = now + ADMISSION_INTERVAL * u32::try_from(seed).unwrap();
            assert!(state.eligible(seed, time));
            state.reserve(seed, time);
            assert!(!state.eligible(seed + 1, time));
            assert!(!state.eligible(seed, time + ADMISSION_INTERVAL));
        }
        assert_eq!(state.entries.len(), MAX_KEYS);
        assert!(!state.entries.contains_key(&1));
        assert!(state.entries.contains_key(&512));
    }

    #[test]
    fn cached_ids_expire_and_refresh_failure_removes_shelf() {
        let now = Instant::now();
        let mut state = State::default();
        state.reserve(7, now);
        state.complete(7, now, Some(vec![8, 9]));
        assert_eq!(state.current(7, now).unwrap().as_slice(), &[8, 9]);
        assert!(state
            .current(7, now + MAX_AGE + Duration::from_secs(1))
            .is_none());
        state.complete(7, now, None);
        assert!(state.current(7, now).is_none());
    }
}
