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
        if !matches!(days, 1 | 7 | 30 | 90) {
            return Err(ExposureError::Invalid);
        }
        let mut tx = self.pool.begin().await?;
        report::limits(&mut tx).await?;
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
        let health = self
            .read_source
            .health(&mut tx, days, summary.until_epoch)
            .await?;
        tx.commit().await?;
        Ok((summary, health))
    }
}
