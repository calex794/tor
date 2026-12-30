//! Bounded candidate generations; PostgreSQL remains the authority for every response.
#[cfg(test)]
mod bitmap;
mod blocks;
mod compact;
mod journal;
mod model;
#[cfg(test)]
mod ranked;
pub(super) mod route;
#[cfg(test)]
mod select;
mod snapshot;

use super::{begin_read, limits};
use crate::domain::editorial::{EditorialError, Viewer};
use snapshot::{Generation, Token};
use sqlx::{postgres::PgRow, PgPool, Postgres, Row, Transaction};
use std::collections::BTreeMap;
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};
use tokio::sync::Mutex;
use tor_contracts::recommendation::ReaderInterests;

const HYDRATE: &str = include_str!("hydrate_keyed.sql");
#[cfg(test)]
const HYDRATE_REFERENCE: &str = include_str!("hydrate.sql");
const MAX_HIDDEN: usize = 4096;
#[cfg(test)]
const MAX_MATCHES: usize = 4096;
const REFRESH_INTERVAL: Duration = Duration::from_secs(1);
// A short singleflight grace avoids a burst of expensive SQL fallbacks on
// one committed edit. This does not extend the caller's serving deadline.
const STALE_GRACE: Duration = Duration::from_millis(25);

#[derive(Default)]
struct State {
    current: Option<Arc<Generation>>,
    retired: Weak<Generation>,
    next_refresh: Option<Instant>,
}

#[derive(Clone, Default)]
pub(super) struct Cache {
    slot: Arc<Mutex<State>>,
    refresh_gate: Arc<Mutex<()>>,
}

type Authority = (i64, i64, bool, i32, i64, Vec<i64>, bool);

impl Cache {
    pub(super) async fn rows(
        &self,
        pool: &PgPool,
        viewer: Option<&Viewer>,
        interests: &ReaderInterests,
        excluded: &[i64],
    ) -> Result<Vec<PgRow>, EditorialError> {
        // The state lock protects only the Arc and refresh bookkeeping.
        // Never hold it during capture, build, authorization or hydration.
        let generation = self
            .slot
            .try_lock()
            .map_err(|_| EditorialError::Unavailable)?
            .current
            .clone();
        let Some(generation) = generation else {
            self.refresh(pool, None);
            return Err(EditorialError::Unavailable);
        };
        let observed = generation.token;
        if let Some(rows) = Self::read(pool, &generation, viewer, interests, excluded).await? {
            return Ok(rows);
        }
        // The live authority rejected this revision/time window. Release
        // both the DB checkout and old Arc before allowing the publisher
        // to catch up; otherwise our readers can obstruct generation retention.
        drop(generation);
        let attempt = route::Attempt::new("stale_retry");
        self.refresh(pool, Some(observed));
        let Some(replacement) = self.replacement_after(observed).await else {
            attempt.finish("miss");
            return Err(EditorialError::Unavailable);
        };
        // At most one retry, under a fresh RR snapshot and the same complete
        // authority/hydration gate. Never reuse the first transaction's
        // user state, exclusions or revision check to authorize newer rows.
        let rows = match Self::read(pool, &replacement, viewer, interests, excluded).await {
            Ok(rows) => rows,
            Err(error) => {
                attempt.finish("error");
                return Err(error);
            }
        };
        if let Some(rows) = rows {
            attempt.finish("hit");
            return Ok(rows);
        }
        attempt.finish("miss");
        let observed = replacement.token;
        drop(replacement);
        self.refresh(pool, Some(observed));
        Err(EditorialError::Unavailable)
    }

    async fn read(
        pool: &PgPool,
        generation: &Generation,
        viewer: Option<&Viewer>,
        interests: &ReaderInterests,
        excluded: &[i64],
    ) -> Result<Option<Vec<PgRow>>, EditorialError> {
        let mut tx = begin_read(pool).await?;
        let rows = read_generation(&mut tx, generation, viewer, interests, excluded).await?;
        tx.commit().await?;
        Ok(rows)
    }

    fn replacement(&self, observed: Token) -> Option<Arc<Generation>> {
        self.slot
            .try_lock()
            .ok()?
            .current
            .as_ref()
            .filter(|next| next.token != observed)
            .cloned()
    }

    async fn replacement_after(&self, observed: Token) -> Option<Arc<Generation>> {
        if let Some(next) = self.replacement(observed) {
            return Some(next);
        }
        // Waiting for singleflight is optional and strictly bounded. The
        // gate is not the state mutex and no SQL connection is held here.
        // On failed/blocked refresh or unchanged token, use exact fallback.
        let permit = tokio::time::timeout(STALE_GRACE, self.refresh_gate.lock())
            .await
            .ok()?;
        drop(permit);
        self.replacement(observed)
    }

    fn refresh(&self, pool: &PgPool, observed: Option<Token>) {
        let Ok(permit) = self.refresh_gate.clone().try_lock_owned() else {
            return;
        };
        let base = {
            let Ok(mut slot) = self.slot.try_lock() else {
                return;
            };
            if slot.current.as_ref().map(|g| g.token) != observed
                || slot.retired.strong_count() != 0
                || slot.next_refresh.is_some_and(|next| Instant::now() < next)
            {
                return;
            }
            slot.next_refresh = Some(Instant::now() + REFRESH_INTERVAL);
            slot.current.clone()
        };
        // Keep only the singleflight permit in the detached task. Readers may
        // clone the published Arc throughout capture/build; read_generation
        // still checks its revision and time against their own live snapshot.
        let pool = pool.clone();
        let state = self.slot.clone();
        drop(tokio::spawn(async move {
            let _permit = permit;
            if let Ok(next) = snapshot::refresh(&pool, base).await {
                let next = Arc::new(next);
                let old = {
                    let mut slot = state.lock().await;
                    // The gate excludes competing publishers. Keep these
                    // conditions explicit so an obsolete build cannot replace
                    // an unexpected generation or break the retention bound.
                    if slot.current.as_ref().map(|g| g.token) != observed
                        || slot.retired.strong_count() != 0
                    {
                        return;
                    }
                    let old = slot.current.replace(next);
                    slot.retired = old.as_ref().map_or_else(Weak::new, Arc::downgrade);
                    old
                };
                // Potentially large deallocation must not hold the state lock.
                // The refresh permit remains held until this drop is complete.
                drop(old);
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
    interests: &ReaderInterests,
    excluded: &[i64],
) -> Result<Option<Vec<PgRow>>, EditorialError> {
    let (revision, stamp, valid, level, bucket, mut hidden, topics_excluded) =
        sqlx::query_as::<_, Authority>(include_str!("authority.sql"))
            .bind(viewer.map(|v| v.user_id))
            .bind(viewer.map(|v| v.session_digest.as_slice()))
            .fetch_one(&mut **tx)
            .await?;
    if !valid {
        return Ok(Some(Vec::new()));
    }
    if !generation.token.permits(revision, stamp) {
        return Ok(None);
    }
    if topics_excluded || hidden.len() > MAX_HIDDEN {
        // Preserve the full HOME-05 exclusion policy through exact SQL.
        return Err(EditorialError::Unavailable);
    }
    hidden.extend_from_slice(excluded);
    let expected = choose(generation, level, bucket, &hidden, interests)?;
    if expected.is_empty() {
        return Ok(Some(Vec::new()));
    }
    let ids = expected.keys().copied().collect::<Vec<_>>();
    // The verified scope belongs to this transaction alone. Never pass it
    // to another snapshot or cache it between requests.
    let rows = sqlx::query(HYDRATE)
        .bind(level)
        .bind(&hidden)
        .bind(&ids)
        .bind(interests.genres())
        .bind(interests.tags())
        .bind(interests.fandoms())
        .fetch_all(&mut **tx)
        .await?;
    verify(&rows, expected)?;
    Ok(Some(rows))
}

// Regression control: demonstrate where the old bounded SQL probe overflowed.
#[cfg(test)]
async fn matching_ids(
    tx: &mut Transaction<'_, Postgres>,
    interests: &ReaderInterests,
) -> Result<Vec<(u64, bool)>, EditorialError> {
    if interests.genres().is_empty()
        && interests.tags().is_empty()
        && interests.fandoms().is_empty()
    {
        return Ok(Vec::new());
    }
    let [strong_genres, strong_tags, strong_fandoms] = interests.strong_topics();
    let rows: Vec<(i64, bool)> = sqlx::query_as(include_str!("matches.sql"))
        .bind(interests.genres())
        .bind(interests.tags())
        .bind(interests.fandoms())
        .bind(strong_genres)
        .bind(strong_tags)
        .bind(strong_fandoms)
        .fetch_all(&mut **tx)
        .await?;
    if rows.len() > MAX_MATCHES {
        return Err(EditorialError::Unavailable);
    }
    let mut matched = rows
        .into_iter()
        .map(|(id, strong)| {
            u64::try_from(id)
                .map(|id| (id, strong))
                .map_err(|_| EditorialError::Unavailable)
        })
        .collect::<Result<Vec<_>, _>>()?;
    matched.sort_unstable_by_key(|&(id, _)| id);
    if !matched.windows(2).all(|p| p[0].0 < p[1].0) {
        return Err(EditorialError::Unavailable);
    }
    Ok(matched)
}

fn choose(
    generation: &Generation,
    level: i32,
    bucket: i64,
    hidden: &[i64],
    interests: &ReaderInterests,
) -> Result<BTreeMap<i64, Option<i64>>, EditorialError> {
    if !(0..=2).contains(&level) || bucket < 0 {
        return Err(EditorialError::Unavailable);
    }
    let mut hidden: Vec<_> = hidden
        .iter()
        .filter_map(|&id| u64::try_from(id).ok())
        .collect();
    hidden.sort_unstable();
    hidden.dedup();
    let matched = generation.topics.matches(
        &generation.index,
        level as usize,
        bucket as u64,
        &hidden,
        interests,
    );
    let (editorial, organic) =
        generation
            .index
            .select_preferred(level as usize, bucket as u64, &hidden, &matched);
    let mut expected = BTreeMap::new();
    for id in editorial.into_iter().chain(organic) {
        let book = generation
            .index
            .book(id)
            .ok_or(EditorialError::Unavailable)?;
        let campaign = (book.campaign != 0).then_some(book.campaign as i64);
        if expected.insert(id as i64, campaign).is_some() {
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
        // Hoist only the current reader's live topic exclusions. Reconstruct
        // the canonical gate to catch accidental changes to any predicate.
        let scope = "WITH reader_topics AS MATERIALIZED (\n    SELECT user_id,excluded_genres,excluded_tags,excluded_fandoms,excluded_owner_ids\n    FROM rec_topic_preferences WHERE user_id=$1\n),\n";
        let scoped = HYDRATE_REFERENCE.strip_prefix(scope).unwrap();
        assert_eq!(
            scoped
                .matches("FROM reader_topics p WHERE p.user_id=$1")
                .count(),
            1
        );
        let canonical = format!("WITH {scoped}").replace(
            "FROM reader_topics p WHERE p.user_id=$1",
            "FROM rec_topic_preferences p WHERE p.user_id=$1",
        );
        assert!(canonical.starts_with(super::super::visibility::VISIBLE_CTE));
        assert_eq!(
            model::MAX_CANDIDATES,
            crate::domain::home_allocation::MAX_CANDIDATES
        );
    }
}

#[cfg(test)]
mod pg_tests;
