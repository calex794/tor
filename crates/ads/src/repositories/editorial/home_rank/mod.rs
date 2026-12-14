//! Bounded candidate generations; PostgreSQL remains the authority for every response.
mod bitmap;
mod diagnostic;
mod model;
mod ranked;
mod select;
mod snapshot;

use super::limits;
use crate::domain::editorial::{EditorialError, Viewer};
use snapshot::{Generation, Token};
use sqlx::{postgres::PgRow, PgPool, Postgres, Row, Transaction};
use std::collections::BTreeMap;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};
use tokio::sync::{Mutex, OwnedMutexGuard};

const HYDRATE: &str = include_str!("hydrate.sql");
const MAX_HIDDEN: usize = 4096;
const REFRESH_INTERVAL: Duration = Duration::from_secs(1);
const REFRESH_WAIT: Duration = Duration::from_millis(100);

#[derive(Default)]
struct State {
    current: Option<Arc<Generation>>,
    retired: Weak<Generation>,
    next_refresh: Option<Instant>,
}

#[derive(Clone, Default)]
pub(super) struct Cache {
    slot: Arc<Mutex<State>>,
    fallback: Arc<Mutex<()>>,
}

type Authority = (i64, i64, bool, i32, i64, Vec<i64>);

impl Cache {
    // Wait for at most a small fraction of the existing HTTP budget. This
    // is called only after rows() has returned and released its checkout.
    pub(super) async fn wait_for_refresh(&self) -> bool {
        if self.slot.try_lock().is_ok() {
            return false;
        }
        tokio::time::timeout(REFRESH_WAIT, self.slot.lock())
            .await
            .is_ok()
    }

    pub(super) fn fallback_permit(&self) -> Option<OwnedMutexGuard<()>> {
        self.fallback.clone().try_lock_owned().ok()
    }

    pub(super) async fn rows(
        &self,
        pool: &PgPool,
        viewer: Option<&Viewer>,
    ) -> Result<Vec<PgRow>, EditorialError> {
        // Do not queue behind a refresh or hold a database checkout waiting for it.
        let mut trace = diagnostic::Trace::new("rows", viewer.is_some(), "generation");
        let generation = self
            .slot
            .try_lock()
            .map_err(|_| EditorialError::Unavailable)?
            .current
            .clone();
        let Some(generation) = generation else {
            trace.step("cold");
            self.refresh(pool, None);
            return Err(EditorialError::Unavailable);
        };
        trace.step("begin");
        let mut tx = pool.begin().await?;
        trace.step("limits");
        limits(&mut tx, true).await?;
        trace.step("read");
        let rows = read_generation(&mut tx, &generation, viewer).await?;
        trace.step("commit");
        tx.commit().await?;
        if let Some(rows) = rows {
            trace.step("done");
            return Ok(rows);
        }
        trace.step("stale");
        let observed = generation.token;
        drop(generation);
        self.refresh(pool, Some(observed));
        Err(EditorialError::Unavailable)
    }

    fn refresh(&self, pool: &PgPool, observed: Option<Token>) {
        let Ok(mut slot) = self.slot.clone().try_lock_owned() else {
            return;
        };
        if slot.current.as_ref().map(|g| g.token) != observed
            || slot.retired.upgrade().is_some()
            || slot.next_refresh.is_some_and(|next| Instant::now() < next)
        {
            return;
        }
        slot.next_refresh = Some(Instant::now() + REFRESH_INTERVAL);
        // Keep the lock in the one owned task. Cancellation of an HTTP caller
        // does not launch a second build or create a third resident generation.
        let pool = pool.clone();
        drop(tokio::spawn(async move {
            let started = Instant::now();
            if let Ok(next) = snapshot::load(&pool).await {
                eprintln!(
                    "HOME_RANK_LOAD_REFRESH ok elapsed_us={} books={} revision={}",
                    started.elapsed().as_micros(),
                    next.books.len(),
                    next.token.0
                );
                slot.retired = slot
                    .current
                    .take()
                    .map_or_else(Weak::new, |old| Arc::downgrade(&old));
                slot.current = Some(Arc::new(next));
            } else {
                eprintln!(
                    "HOME_RANK_LOAD_REFRESH error elapsed_us={}",
                    started.elapsed().as_micros()
                );
            }
        }));
    }
}

// None means the generation cannot be used in this database snapshot.
// The caller must never treat it as an empty successful shelf.
async fn read_generation(
    tx: &mut Transaction<'_, Postgres>,
    generation: &Generation,
    viewer: Option<&Viewer>,
) -> Result<Option<Vec<PgRow>>, EditorialError> {
    let mut trace = diagnostic::Trace::new("read", viewer.is_some(), "authority");
    let (revision, stamp, valid, level, bucket, hidden) =
        sqlx::query_as::<_, Authority>(include_str!("authority.sql"))
            .bind(viewer.map(|v| v.user_id))
            .bind(viewer.map(|v| v.session_digest.as_slice()))
            .fetch_one(&mut **tx)
            .await?;
    if !valid {
        trace.step("denied");
        return Ok(Some(Vec::new()));
    }
    if !generation.token.permits(revision, stamp) {
        trace.step("stale");
        return Ok(None);
    }
    trace.step("choose");
    if hidden.len() > MAX_HIDDEN {
        return Err(EditorialError::Unavailable);
    }
    let expected = choose(generation, level, bucket, &hidden)?;
    if expected.is_empty() {
        trace.step("empty");
        return Ok(Some(Vec::new()));
    }
    let ids = expected.keys().copied().collect::<Vec<_>>();
    trace.step("hydrate");
    let rows = sqlx::query(diagnostic::hydrate_sql())
        .bind(viewer.map(|v| v.user_id))
        .bind(viewer.map(|v| v.session_digest.as_slice()))
        .bind(&ids)
        .fetch_all(&mut **tx)
        .await?;
    trace.step("verify");
    verify(&rows, expected)?;
    trace.step("done");
    Ok(Some(rows))
}

fn choose(
    generation: &Generation,
    level: i32,
    bucket: i64,
    hidden: &[i64],
) -> Result<BTreeMap<i64, Option<i64>>, EditorialError> {
    if !(0..=2).contains(&level) || bucket < 0 {
        return Err(EditorialError::Unavailable);
    }
    let hidden = hidden
        .iter()
        .filter_map(|&id| {
            let id = u64::try_from(id).ok()?;
            generation.books.binary_search_by_key(&id, |b| b.id).ok()
        })
        .collect();
    let viewer = model::Viewer {
        level: level as u8,
        valid: true,
        all_hidden: false,
        hidden,
        bucket: bucket as u64,
    };
    let chosen = generation.index.select(&generation.books, &viewer);
    let mut expected = BTreeMap::new();
    for index in chosen.editorial.into_iter().chain(chosen.organic) {
        let book = generation.books[index];
        let campaign = (book.campaign != 0).then_some(book.campaign as i64);
        if expected.insert(book.id as i64, campaign).is_some() {
            return Err(EditorialError::Unavailable);
        }
    }
    Ok(expected)
}

fn verify(rows: &[PgRow], mut expected: BTreeMap<i64, Option<i64>>) -> Result<(), EditorialError> {
    for row in rows {
        let id: i64 = row.try_get("book_id")?;
        let campaign: Option<i64> = row.try_get("campaign_id")?;
        if expected.remove(&id) != Some(campaign) {
            return Err(EditorialError::Unavailable);
        }
    }
    if !expected.is_empty() {
        return Err(EditorialError::Unavailable);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_requires_revision_and_half_open_time_window() {
        let token = Token(5, 100, 200);
        assert!(token.permits(5, 100));
        assert!(token.permits(5, 199));
        assert!(!token.permits(5, 99));
        assert!(!token.permits(5, 200));
        assert!(!token.permits(4, 150));
        assert!(!token.permits(6, 150));
    }

    #[test]
    fn hydration_keeps_the_live_visibility_gate() {
        assert!(HYDRATE.starts_with(super::super::visibility::VISIBLE_CTE));
        assert!(diagnostic::HYDRATE_M2.starts_with(super::super::visibility::VISIBLE_CTE));
        assert_eq!(
            model::MAX_CANDIDATES,
            crate::domain::home_allocation::MAX_CANDIDATES
        );
    }
}

#[cfg(test)]
mod pg_tests;
