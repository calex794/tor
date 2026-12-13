//! One process-local, reader-independent rank; never cache authorized cards.
use super::{DayPopularitySnapshot, PgShowcases};
use crate::domain::{SearchBook, SearchError};
use crate::services::showcases::MAX_SHOWCASE_SIZE;
use sqlx::PgPool;
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const REFRESH_INTERVAL: Duration = Duration::from_secs(60);
const MAX_SNAPSHOT_AGE: Duration = Duration::from_secs(120);

#[derive(Default)]
struct State {
    snapshot: Option<(Instant, Arc<DayPopularitySnapshot>)>,
    next_refresh: Option<Instant>,
}

impl State {
    fn current(&self, now: Instant) -> Option<Arc<DayPopularitySnapshot>> {
        let (published, snapshot) = self.snapshot.as_ref()?;
        (now.saturating_duration_since(*published) < MAX_SNAPSHOT_AGE)
            .then(|| snapshot.clone())
    }

    fn reserve(&mut self, now: Instant) -> Option<Instant> {
        if self.next_refresh.is_some_and(|next| now < next) {
            return None;
        }
        let next = now + REFRESH_INTERVAL;
        self.next_refresh = Some(next);
        Some(next)
    }

    fn complete(
        &mut self,
        reservation: Instant,
        now: Instant,
        result: Option<DayPopularitySnapshot>,
    ) {
        if self.next_refresh == Some(reservation) {
            self.snapshot = result.map(|snapshot| (now, Arc::new(snapshot)));
        }
    }
}

/// Construct once per application and clone for requests. The store is
/// always unscoped; only the final bounded hydration sees the session digest.
#[derive(Clone)]
pub struct DayPopularityCache {
    store: PgShowcases,
    state: Arc<Mutex<State>>,
}

impl DayPopularityCache {
    pub fn new(pool: PgPool) -> Self {
        Self {
            store: PgShowcases::new(pool),
            state: Arc::new(Mutex::new(State::default())),
        }
    }

    /// The caller must omit the optional shelf on error. Cold, contended or
    /// expired snapshots return no cards rather than wait for aggregation.
    pub async fn cards(
        &self,
        session_digest: Option<[u8; 32]>,
        limit: usize,
    ) -> Result<Vec<SearchBook>, SearchError> {
        if !(1..=MAX_SHOWCASE_SIZE).contains(&limit) {
            return Err(SearchError::Invalid);
        }
        let Some(snapshot) = self.snapshot() else {
            return Ok(Vec::new());
        };
        let ids = snapshot
            .rows
            .iter()
            .map(|row| row.book_id)
            .collect::<Vec<_>>();
        self.store
            .clone()
            .with_session_digest(session_digest)
            .live_ranked_public(&ids, limit)
            .await
    }

    fn snapshot(&self) -> Option<Arc<DayPopularitySnapshot>> {
        let mut state = self.state.try_lock().ok()?;
        let now = Instant::now();
        let current = state.current(now);
        let reservation = state.reserve(now);
        drop(state);
        if let Some(reservation) = reservation {
            let cache = self.clone();
            // The refresh already has a two-second total deadline. It only
            // reads canonical facts; no request waits for the task.
            drop(tokio::spawn(async move {
                let result = cache.store.day_popularity_snapshot().await.ok();
                if let Ok(mut state) = cache.state.lock() {
                    state.complete(reservation, Instant::now(), result);
                }
            }));
        }
        current
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repositories::showcases::DayPopularity;

    fn sample() -> DayPopularitySnapshot {
        DayPopularitySnapshot {
            until_epoch: 3600,
            rows: vec![DayPopularity {
                book_id: 7,
                confirmed_readers: 3,
            }],
        }
    }

    #[test]
    fn cold_and_warm_requests_share_one_reservation_and_expire() {
        let now = Instant::now();
        let mut state = State::default();
        assert!(state.current(now).is_none());
        let ticket = state.reserve(now).unwrap();
        for _ in 0..1000 {
            assert!(state.reserve(now).is_none());
        }
        state.complete(ticket, now, Some(sample()));
        assert!(state.current(now).is_some());
        assert!(state.current(now + MAX_SNAPSHOT_AGE).is_none());
        let newer = state.reserve(now + REFRESH_INTERVAL).unwrap();
        state.complete(ticket, now + REFRESH_INTERVAL, None);
        assert!(state.current(now + REFRESH_INTERVAL).is_some());
        state.complete(newer, now + REFRESH_INTERVAL, None);
        assert!(state.current(now + REFRESH_INTERVAL).is_none());
    }
}
