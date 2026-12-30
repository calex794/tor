//! Read one of four numeric snapshots. No cache miss can start a refresh.
use super::{ExposureError, PgFlowEngine};
use sqlx::Row;

#[derive(Clone, Copy, Debug)]
pub struct ReadingCatalogueSnapshot {
    pub until_day: i64,
    pub captured_at: i64,
    pub eligible_books: Option<i64>,
    pub current_books: Option<i64>,
    pub previous_only_books: Option<i64>,
    pub unknown_books: Option<i64>,
    pub visible: Option<i64>,
    pub active: Option<i64>,
    pub guest_visible: Option<i64>,
    pub ambiguous: Option<i64>,
    pub previous_visible: Option<i64>,
    pub pending: bool,
}

impl PgFlowEngine {
    /// Read at most 50 indexed period keys and qualify at most 20. This
    /// optional input is consumed by a shared background cache, never by
    /// the request-time homepage allocator. No raw session or receipt read.
    pub async fn reading_rank_candidates(&self) -> Result<Vec<i64>, ExposureError> {
        let mut tx = self
            .pool
            .begin_with(
                "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY;
                 SET LOCAL statement_timeout='60ms'; SET LOCAL lock_timeout='20ms';
                 SET LOCAL transaction_timeout='80ms'; SET LOCAL work_mem='2MB';
                 SET LOCAL max_parallel_workers_per_gather=0",
            )
            .await?;
        let ids = sqlx::query_scalar(include_str!("quality/rank_candidates.sql"))
            .fetch_all(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(ids)
    }

    pub async fn reading_catalog_snapshot(
        &self,
        days: i32,
    ) -> Result<Option<ReadingCatalogueSnapshot>, ExposureError> {
        if !matches!(days, 1 | 7 | 30 | 90) {
            return Err(ExposureError::Invalid);
        }
        // The optional snapshot has its own small budget inside the
        // original HTTP deadline. Cancellation cannot leave a long SQL read.
        let mut tx = self
            .pool
            .begin_with(
                "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY;
                 SET LOCAL statement_timeout='60ms'; SET LOCAL lock_timeout='20ms';
                 SET LOCAL transaction_timeout='80ms'; SET LOCAL max_parallel_workers_per_gather=0",
            )
            .await?;
        let row = sqlx::query(
            "SELECT until_day,captured_at,eligible_books,current_books,previous_only_books,
                    unknown_books,visible,active,guest_visible,ambiguous,previous_visible,pending
             FROM public.flow_reading_catalog_snapshot
             WHERE days=$1
               AND until_day=floor(extract(epoch FROM transaction_timestamp())/86400)::bigint+1
               AND captured_at BETWEEN extract(epoch FROM transaction_timestamp())::bigint-300
                                   AND extract(epoch FROM transaction_timestamp())::bigint",
        )
        .bind(days as i16)
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        row.map(|r| {
            Ok(ReadingCatalogueSnapshot {
                until_day: r.try_get("until_day")?,
                captured_at: r.try_get("captured_at")?,
                eligible_books: r.try_get("eligible_books")?,
                current_books: r.try_get("current_books")?,
                previous_only_books: r.try_get("previous_only_books")?,
                unknown_books: r.try_get("unknown_books")?,
                visible: r.try_get("visible")?,
                active: r.try_get("active")?,
                guest_visible: r.try_get("guest_visible")?,
                ambiguous: r.try_get("ambiguous")?,
                previous_visible: r.try_get("previous_visible")?,
                pending: r.try_get("pending")?,
            })
        })
        .transpose()
    }
}
