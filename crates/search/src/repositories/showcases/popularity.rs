//! HOME-05D2: shared daily rank from retained C-verified reading facts.
//! This snapshot is not a visibility grant or a per-reader recommendation.
use super::PgShowcases;
use crate::domain::SearchError;
use std::time::Duration;

mod cache;
mod live;
mod period_batch;
mod generation;
mod rank_cache;
pub use cache::DayPopularityCache;
pub use generation::{HomeRankEntry, HomeRankGeneration, HomeRankPeriod};
pub use rank_cache::HomeRanksCache;
pub use period_batch::{MAX_PERIOD_SCORE_BATCH, PeriodScore};

const MAX_DAY_CANDIDATES: i64 = 512;

/// Exact SQL for refresh and PostgreSQL performance acceptance.
/// The upper bound is exclusive and is supplied by the database clock.
pub const DAY_POPULARITY_SQL: &str = concat!(
    "SELECT c.book_id,COUNT(DISTINCT c.user_id) AS readers
",
    verified_free_reader_source!(
        "c.completed_at>=to_timestamp(($1::bigint-86400)::double precision)
                 AND c.completed_at<to_timestamp($1::bigint::double precision)",
        "c.user_id IS DISTINCT FROM valid.owner_user_id"
    ),
    "GROUP BY c.book_id
     HAVING COUNT(DISTINCT c.user_id)>=3
     ORDER BY readers DESC,c.book_id DESC LIMIT $2"
);

// Acceptance-only reference queries. Never execute these historical scans
// from the homepage or its request-triggered cache refresh. Both queries share
// the existing eligibility predicate; independent fixtures exercise that gate.
pub const PERIOD_POPULARITY_REFERENCE_SQL: &str = concat!(
    "SELECT c.book_id,
       COUNT(DISTINCT c.user_id) FILTER (
         WHERE c.completed_at>=to_timestamp(($1::bigint-86400)::double precision)),
       COUNT(DISTINCT c.user_id) FILTER (
         WHERE c.completed_at>=to_timestamp(($1::bigint-604800)::double precision)),
       COUNT(DISTINCT c.user_id) FILTER (
         WHERE c.completed_at>=to_timestamp(($1::bigint-2592000)::double precision)),
       COUNT(DISTINCT c.user_id)
",
    verified_free_reader_source!(
        "c.completed_at<to_timestamp($1::bigint::double precision)
         AND c.book_id=ANY($2::bigint[])",
        "c.user_id IS DISTINCT FROM valid.owner_user_id"
    ),
    "GROUP BY c.book_id ORDER BY c.book_id"
);

/// A compact last-seen candidate evaluated against the reference above.
/// The query is also used by the bounded offline refresh candidate.
/// All four windows end at the same exclusive watermark. A single maximum
/// per eligible book/account suffices for nested windows, but NOT for disjoint
/// growth windows or an arbitrary historical interval.
pub const PERIOD_POPULARITY_LAST_SEEN_SQL: &str = concat!(
    "WITH pairs AS (
       SELECT c.book_id,c.user_id,MAX(c.completed_at) AS last_seen
",
    verified_free_reader_source!(
        "c.completed_at<to_timestamp($1::bigint::double precision)
         AND c.book_id=ANY($2::bigint[])",
        "c.user_id IS DISTINCT FROM valid.owner_user_id"
    ),
    "GROUP BY c.book_id,c.user_id
     )
     SELECT book_id,
       COUNT(*) FILTER (
         WHERE last_seen>=to_timestamp(($1::bigint-86400)::double precision)),
       COUNT(*) FILTER (
         WHERE last_seen>=to_timestamp(($1::bigint-604800)::double precision)),
       COUNT(*) FILTER (
         WHERE last_seen>=to_timestamp(($1::bigint-2592000)::double precision)),
       COUNT(*)
     FROM pairs GROUP BY book_id ORDER BY book_id"
);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DayPopularity {
    pub book_id: u64,
    pub confirmed_readers: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DayPopularitySnapshot {
    pub until_epoch: i64,
    pub rows: Vec<DayPopularity>,
}

impl PgShowcases {
    /// Refresh-only read: one bounded snapshot shared across readers.
    /// The consumer must recheck current ACL/exclusions before display.
    pub async fn day_popularity_snapshot(&self) -> Result<DayPopularitySnapshot, SearchError> {
        if self.session_digest.is_some() {
            return Err(SearchError::Invalid);
        }
        tokio::time::timeout(Duration::from_secs(2), self.day_popularity_inner())
            .await
            .map_err(|_| SearchError::Unavailable)?
    }

    async fn day_popularity_inner(&self) -> Result<DayPopularitySnapshot, SearchError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| SearchError::Unavailable)?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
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
        let until_epoch: i64 =
            sqlx::query_scalar("SELECT floor(extract(epoch FROM now())/3600)::bigint*3600")
                .fetch_one(&mut *tx)
                .await
                .map_err(|_| SearchError::Unavailable)?;
        let ranked: Vec<(i64, i64)> = sqlx::query_as(DAY_POPULARITY_SQL)
            .bind(until_epoch)
            .bind(MAX_DAY_CANDIDATES)
            .fetch_all(&mut *tx)
            .await
            .map_err(|_| SearchError::Unavailable)?;
        tx.commit().await.map_err(|_| SearchError::Unavailable)?;
        let rows = ranked
            .into_iter()
            .map(|(book, readers)| {
                let book_id = u64::try_from(book).map_err(|_| SearchError::Unavailable)?;
                let confirmed_readers =
                    u64::try_from(readers).map_err(|_| SearchError::Unavailable)?;
                Ok(DayPopularity {
                    book_id,
                    confirmed_readers,
                })
            })
            .collect::<Result<Vec<_>, SearchError>>()?;
        Ok(DayPopularitySnapshot { until_epoch, rows })
    }
}
