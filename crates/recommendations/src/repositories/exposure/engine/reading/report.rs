//! Site-wide finalized-session cohorts. UTC finalization day is not reading day.
use super::{unsigned, ExposureError, PgFlowEngine};
use crate::repositories::exposure::report::limits;
use sqlx::Row;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReadingSessionDay {
    pub close_day: i64,
    pub sessions: u64,
    pub foreground_slots: u64,
    pub engaged_slots: u64,
    pub edition_count: u64,
    pub segment_bits: u64,
    pub guest_sessions: u64,
    pub guest_foreground_slots: u64,
    pub guest_engaged_slots: u64,
    pub guest_edition_count: u64,
    pub guest_segment_bits: u64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReadingSessionReport {
    pub checked_at_epoch: i64,
    pub first_day: i64,
    pub until_day: i64,
    pub rows: Vec<ReadingSessionDay>,
}

impl PgFlowEngine {
    /// 1/7/30/90 UTC calendar days, including the incomplete current day.
    /// No generated zero rows, live-session scans, or per-book attribution.
    pub async fn reading_session_report(
        &self,
        days: i32,
    ) -> Result<ReadingSessionReport, ExposureError> {
        if !matches!(days, 1 | 7 | 30 | 90) {
            return Err(ExposureError::Invalid);
        }
        let mut tx = self.pool.begin().await?;
        limits(&mut tx).await?;
        let checked_at_epoch: i64 =
            sqlx::query_scalar("SELECT floor(extract(epoch FROM transaction_timestamp()))::bigint")
                .fetch_one(&mut *tx)
                .await?;
        let until_day = checked_at_epoch.div_euclid(86400) + 1;
        let first_day = until_day - i64::from(days);
        let rows = sqlx::query(
            "SELECT close_day,sessions,foreground_slots,engaged_slots,edition_count,segment_bits,
                    guest_sessions,guest_foreground_slots,guest_engaged_slots,guest_edition_count,guest_segment_bits
             FROM public.flow_reading_daily WHERE close_day >= $1 AND close_day < $2
             ORDER BY close_day",
        )
        .bind(first_day)
        .bind(until_day)
        .fetch_all(&mut *tx)
        .await?
        .into_iter()
        .map(|row| {
            Ok(ReadingSessionDay {
                close_day: row.try_get("close_day")?,
                sessions: unsigned(row.try_get("sessions")?)?,
                foreground_slots: unsigned(row.try_get("foreground_slots")?)?,
                engaged_slots: unsigned(row.try_get("engaged_slots")?)?,
                edition_count: unsigned(row.try_get("edition_count")?)?,
                segment_bits: unsigned(row.try_get("segment_bits")?)?,
                guest_sessions: unsigned(row.try_get("guest_sessions")?)?,
                guest_foreground_slots: unsigned(row.try_get("guest_foreground_slots")?)?,
                guest_engaged_slots: unsigned(row.try_get("guest_engaged_slots")?)?,
                guest_edition_count: unsigned(row.try_get("guest_edition_count")?)?,
                guest_segment_bits: unsigned(row.try_get("guest_segment_bits")?)?,
            })
        })
        .collect::<Result<Vec<_>, ExposureError>>()?;
        tx.commit().await?;
        Ok(ReadingSessionReport {
            checked_at_epoch,
            first_day,
            until_day,
            rows,
        })
    }
}
