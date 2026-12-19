//! Retained publication and explicit continuation facts, not a second collector.
use super::{unavailable, validate_period, AudienceError, PgAudience};
use sqlx::{postgres::PgRow, Row};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PublicationPeriod {
    pub releases: Option<i64>,
    pub requests: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PublicationTrends {
    pub current: PublicationPeriod,
    pub previous: PublicationPeriod,
    pub until_day: String,
    pub oldest_snapshot: Option<String>,
    pub newest_snapshot: Option<String>,
}

fn period(row: &PgRow) -> Result<PublicationPeriod, AudienceError> {
    Ok(PublicationPeriod {
        releases: row.try_get("releases").map_err(unavailable)?,
        requests: row.try_get("requests").map_err(unavailable)?,
    })
}

impl PgAudience {
    /// Refresh one closed UTC day outside HTTP with a capped indexed scan.
    pub async fn refresh_publication_day(&self, ago: i32) -> Result<(), AudienceError> {
        if !(1..=180).contains(&ago) {
            return Err(AudienceError::Invalid);
        }
        let mut tx = self
            .pool
            .begin_with(
                "BEGIN; SET LOCAL statement_timeout='150ms'; SET LOCAL lock_timeout='25ms';
                 SET LOCAL transaction_timeout='190ms'; SET LOCAL work_mem='2MB';
                 SET LOCAL max_parallel_workers_per_gather=0",
            )
            .await
            .map_err(unavailable)?;
        sqlx::query(include_str!("publication_refresh.sql"))
            .bind(ago)
            .execute(&mut *tx)
            .await
            .map_err(unavailable)?;
        tx.commit().await.map_err(unavailable)?;
        Ok(())
    }

    /// Sitewide reads daily aggregates; one-book reads use book/time indexes
    /// and a hard source cap. Caller owes live scoped authorization.
    pub async fn publication_trends(
        &self,
        days: i32,
        book: Option<i64>,
    ) -> Result<PublicationTrends, AudienceError> {
        validate_period(days)?;
        if book.is_some_and(|id| id <= 0) {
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
        let rows = if let Some(id) = book {
            sqlx::query(include_str!("publication_book.sql"))
                .bind(days)
                .bind(id)
                .fetch_all(&mut *tx)
                .await
                .map_err(unavailable)?
        } else {
            sqlx::query(include_str!("publication_site.sql"))
                .bind(days)
                .fetch_all(&mut *tx)
                .await
                .map_err(unavailable)?
        };
        tx.commit().await.map_err(unavailable)?;
        if rows.len() != 2 {
            return Err(AudienceError::Unavailable);
        }
        Ok(PublicationTrends {
            current: period(&rows[0])?,
            previous: period(&rows[1])?,
            until_day: rows[0].try_get("until_day").map_err(unavailable)?,
            oldest_snapshot: rows[0].try_get("oldest_snapshot").map_err(unavailable)?,
            newest_snapshot: rows[0].try_get("newest_snapshot").map_err(unavailable)?,
        })
    }
}
