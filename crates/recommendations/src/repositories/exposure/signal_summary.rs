//! Only the global aggregates consumed by the periodic FLOW signal worker.
use super::*;
use crate::domain::exposure_health::ExposureHealth;

impl PgExposure {
    /// Same closed-hour boundary and live catalogue eligibility as the full
    /// report. Health is read in the very same repeatable-read transaction.
    pub async fn signal_summary_closed_with_health(
        &self,
        days: i32,
    ) -> Result<(ExposureSignalSummary, ExposureHealth), ExposureError> {
        let (summary, health) = self.signal_summary_inner(days, false).await?;
        Ok((summary.ok_or(ExposureError::Unavailable)?, health))
    }

    /// The background policy cannot decide low exposure or a change from an
    /// incomplete current window. Report coverage first; skip the expensive
    /// catalogue denominator only when its result cannot affect any rule.
    pub async fn signal_summary_for_policy(
        &self,
        days: i32,
    ) -> Result<(Option<ExposureSignalSummary>, ExposureHealth), ExposureError> {
        self.signal_summary_inner(days, self.compact_reads()).await
    }

    async fn signal_summary_inner(
        &self,
        days: i32,
        require_current: bool,
    ) -> Result<(Option<ExposureSignalSummary>, ExposureHealth), ExposureError> {
        if !matches!(days, 1 | 7 | 30 | 90) {
            return Err(ExposureError::Invalid);
        }
        let mut tx = self.pool.begin().await?;
        report::limits(&mut tx).await?;
        let until: i64 =
            sqlx::query_scalar("SELECT floor((extract(epoch FROM now())-900)/3600)::bigint*3600")
                .fetch_one(&mut *tx)
                .await?;
        let health = self.read_source.health(&mut tx, days, until).await?;
        if require_current && !health.current.complete(days) {
            tx.commit().await?;
            return Ok((None, health));
        }
        let row = sqlx::query(self.read_source.sql(include_str!("signal_summary.sql")))
            .bind(days)
            .fetch_one(&mut *tx)
            .await?;
        let summary = ExposureSignalSummary {
            until_epoch: row.try_get("until_epoch")?,
            books: row.try_get("books")?,
            current: counts(&row, "")?,
            previous: counts(&row, "previous_")?,
            low_observed_books: row.try_get("low_books")?,
            unknown_books: row.try_get("unknown_books")?,
            genres: GenreExposureSummary {
                genres: row.try_get("genres")?,
                low_observed: row.try_get("low")?,
                unknown: row.try_get("unknown")?,
                low_labels: row.try_get("low_labels")?,
            },
        };
        if summary.until_epoch != health.until_epoch {
            return Err(ExposureError::Unavailable);
        }
        tx.commit().await?;
        Ok((Some(summary), health))
    }
}
