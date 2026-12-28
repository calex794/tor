use super::{unavailable, validate_period, AudienceError, PgAudience, ReportTimeout};
use crate::services::audience::{ClosedReadingCounts, ClosedReadingQuality, ClosedReadingReport};
use sqlx::Row;

impl PgAudience {
    /// The starts and canonical account/book completions use one read-only MVCC
    /// snapshot and one completed UTC-hour boundary. No identity leaves SQL.
    pub async fn closed_report(&self, days: i32) -> Result<ClosedReadingReport, AudienceError> {
        validate_period(days)?;
        let mut tx = self.begin_report(ReportTimeout::StatementAndLock).await?;
        let rows = sqlx::query(include_str!("closed.sql"))
            .bind(days)
            .fetch_all(&mut *tx)
            .await
            .map_err(unavailable)?;
        if rows.len() != 2 {
            return Err(AudienceError::Unavailable);
        }
        let counts = |row: &sqlx::postgres::PgRow| -> Result<ClosedReadingCounts, AudienceError> {
            Ok(ClosedReadingCounts {
                starts: row.try_get("starts").map_err(unavailable)?,
                completed_book_pairs: row.try_get("completed_book_pairs").map_err(unavailable)?,
            })
        };
        let quality = |row: &sqlx::postgres::PgRow| -> Result<ClosedReadingQuality, AudienceError> {
            let quality = ClosedReadingQuality {
                start_unknown_hours: row.try_get("start_unknown_hours").map_err(unavailable)?,
                completion_unknown_hours: row
                    .try_get("completion_unknown_hours")
                    .map_err(unavailable)?,
            };
            if !(0..=days * 24).contains(&quality.start_unknown_hours)
                || !(0..=days * 24).contains(&quality.completion_unknown_hours)
            {
                return Err(AudienceError::Unavailable);
            }
            Ok(quality)
        };
        let report = ClosedReadingReport {
            days,
            measured_at_utc: rows[0].try_get("measured_at_utc").map_err(unavailable)?,
            until_epoch: rows[0].try_get("until_epoch").map_err(unavailable)?,
            current: counts(&rows[0])?,
            previous: counts(&rows[1])?,
            current_quality: quality(&rows[0])?,
            previous_quality: quality(&rows[1])?,
        };
        tx.commit().await.map_err(unavailable)?;
        Ok(report)
    }
}
