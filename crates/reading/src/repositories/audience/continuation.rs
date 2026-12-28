//! Same-book follow-on reading over retained C proofs, never click attribution.
use super::{unavailable, validate_period, AudienceError, PgAudience};
use sqlx::{postgres::PgRow, Row};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChapterContinuationCounts {
    pub enrolled: i64,
    pub continued: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChapterContinuationReport {
    pub mature_until_day: String,
    pub current: Option<ChapterContinuationCounts>,
    pub previous: Option<ChapterContinuationCounts>,
}

fn period(row: &PgRow) -> Result<Option<ChapterContinuationCounts>, AudienceError> {
    let available: bool = row.try_get("available").map_err(unavailable)?;
    let enrolled: i64 = row.try_get("enrolled").map_err(unavailable)?;
    let continued: i64 = row.try_get("continued").map_err(unavailable)?;
    if enrolled < 0 || continued < 0 || continued > enrolled {
        return Err(AudienceError::Unavailable);
    }
    Ok(available.then_some(ChapterContinuationCounts {
        enrolled,
        continued,
    }))
}

impl PgAudience {
    /// One authorized book, two equal mature UTC cohorts. Each account enters
    /// once per cohort at its first retained completion in that cohort.
    /// No identity leaves SQL; starts must occur after completion and refer
    /// to another chapter. This is not immediate-next navigation or all visits.
    pub async fn author_book_continuation(
        &self,
        days: i32,
        book: i64,
    ) -> Result<ChapterContinuationReport, AudienceError> {
        validate_period(days)?;
        if book <= 0 {
            return Err(AudienceError::Invalid);
        }
        let mut tx = self
            .pool
            .begin_with(
                "BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY;
                 SET LOCAL statement_timeout='100ms'; SET LOCAL lock_timeout='25ms';
                 SET LOCAL transaction_timeout='120ms'; SET LOCAL work_mem='2MB';
                 SET LOCAL max_parallel_workers_per_gather=0",
            )
            .await
            .map_err(unavailable)?;
        let rows = sqlx::query(include_str!("continuation.sql"))
            .bind(days)
            .bind(book)
            .fetch_all(&mut *tx)
            .await
            .map_err(unavailable)?;
        tx.commit().await.map_err(unavailable)?;
        if rows.len() != 2 {
            return Err(AudienceError::Unavailable);
        }
        Ok(ChapterContinuationReport {
            mature_until_day: rows[0].try_get("mature_until_day").map_err(unavailable)?,
            current: period(&rows[0])?,
            previous: period(&rows[1])?,
        })
    }
}
