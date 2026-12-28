//! Observation-time read model over the existing bounded RIL batch pipeline.
use super::{unavailable, PgFlowAudience};
use crate::services::{
    audience::FlowHourlyError,
    observed_audience::{
        observed_hours, observed_report, validate_zone, ObservedAnchor, ObservedAudienceReport,
        ObservedHour,
    },
};
use crate::{domain::html_health::HtmlHealthReport, repositories::PgHtmlHealth};
use sqlx::Row;

// Report phases are measured only in debug builds. Drop also records the
// phase interrupted by the HTTP deadline, without logging SQL or identities.
#[cfg(debug_assertions)]
struct SnapshotTrace {
    days: i32,
    phase: &'static str,
    started: std::time::Instant,
}

#[cfg(debug_assertions)]
impl SnapshotTrace {
    fn new(days: i32) -> Self {
        Self {
            days,
            phase: "pool_setup",
            started: std::time::Instant::now(),
        }
    }

    fn log(&self, outcome: &str) {
        let elapsed_ms = self.started.elapsed().as_millis();
        if elapsed_ms >= 100 || outcome == "interrupted" {
            eprintln!(
                "TOR_HTML_SNAPSHOT days={} phase={} elapsed_ms={elapsed_ms} outcome={outcome}",
                self.days, self.phase
            );
        }
    }

    fn next(&mut self, phase: &'static str) {
        self.log("completed");
        self.phase = phase;
        self.started = std::time::Instant::now();
    }

    fn finish(mut self) {
        self.log("completed");
        self.phase = "finished";
    }
}

#[cfg(debug_assertions)]
impl Drop for SnapshotTrace {
    fn drop(&mut self) {
        if self.phase != "finished" {
            self.log("interrupted");
        }
    }
}

impl PgFlowAudience {
    /// Complete UTC-hour intervals, localized for display including DST repeats.
    pub async fn observed_report(
        &self,
        days: i32,
        zone: &str,
    ) -> Result<ObservedAudienceReport, FlowHourlyError> {
        self.observed_snapshot(days, zone, false)
            .await
            .map(|value| value.0)
    }
    /// Counts and their durable quality proof share one repeatable-read snapshot.
    /// A later checkpoint cannot certify counts omitted by an earlier read.
    pub async fn observed_health_report(
        &self,
        days: i32,
        zone: &str,
    ) -> Result<(ObservedAudienceReport, Option<HtmlHealthReport>), FlowHourlyError> {
        self.observed_snapshot(days, zone, true).await
    }
    async fn observed_snapshot(
        &self,
        days: i32,
        zone: &str,
        with_health: bool,
    ) -> Result<(ObservedAudienceReport, Option<HtmlHealthReport>), FlowHourlyError> {
        let count = i32::try_from(observed_hours(days)?).map_err(|_| FlowHourlyError::Invalid)?;
        let zone = validate_zone(zone)?;
        #[cfg(debug_assertions)]
        let mut trace = SnapshotTrace::new(days);
        let mut tx = self.pool.begin().await.map_err(unavailable)?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
            .execute(&mut *tx)
            .await
            .map_err(unavailable)?;
        sqlx::query("SELECT set_config('statement_timeout','750ms',true),set_config('lock_timeout','75ms',true)")
            .execute(&mut *tx)
            .await
            .map_err(unavailable)?;
        #[cfg(debug_assertions)]
        trace.next("observed_sql");
        let rows = sqlx::query(include_str!("observed.sql"))
            .bind(count)
            .bind(zone)
            .fetch_all(&mut *tx)
            .await
            .map_err(unavailable)?;
        #[cfg(debug_assertions)]
        trace.next("decode_and_reduce");
        let first = rows.first().ok_or(FlowHourlyError::Unavailable)?;
        let anchor = ObservedAnchor {
            measured_at_utc: first.try_get("measured_at_utc").map_err(unavailable)?,
            until_epoch: first.try_get("until_epoch").map_err(unavailable)?,
            until_utc: first.try_get("until_utc").map_err(unavailable)?,
            current_from_utc: first.try_get("current_from_utc").map_err(unavailable)?,
            previous_from_utc: first.try_get("previous_from_utc").map_err(unavailable)?,
            persisted_discards: first.try_get("discarded").map_err(unavailable)?,
        };
        let mut hours = Vec::with_capacity(rows.len());
        for row in rows {
            hours.push(ObservedHour {
                epoch: row.try_get("hour_epoch").map_err(unavailable)?,
                local_label: row.try_get("local_label").map_err(unavailable)?,
                offset_minutes: row.try_get("offset_minutes").map_err(unavailable)?,
                weekday: usize::try_from(row.try_get::<i32, _>("weekday").map_err(unavailable)?)
                    .map_err(|_| FlowHourlyError::Unavailable)?,
                local_hour: usize::try_from(
                    row.try_get::<i32, _>("local_hour").map_err(unavailable)?,
                )
                .map_err(|_| FlowHourlyError::Unavailable)?,
                views: [
                    row.try_get("views_0").map_err(unavailable)?,
                    row.try_get("views_1").map_err(unavailable)?,
                    row.try_get("views_2").map_err(unavailable)?,
                    row.try_get("views_3").map_err(unavailable)?,
                ],
                sources: [
                    row.try_get("source_0").map_err(unavailable)?,
                    row.try_get("source_1").map_err(unavailable)?,
                    row.try_get("source_2").map_err(unavailable)?,
                    row.try_get("source_3").map_err(unavailable)?,
                ],
            });
        }
        let report = observed_report(days, zone, anchor, hours)?;
        #[cfg(debug_assertions)]
        trace.next("health_capability");
        let health = if with_health
            && PgHtmlHealth::capability_in(&mut tx)
                .await
                .map_err(|_| FlowHourlyError::Unavailable)?
        {
            #[cfg(debug_assertions)]
            trace.next("health_query");
            Some(
                PgHtmlHealth::read_in(&mut tx, days, report.current.until_epoch)
                    .await
                    .map_err(|_| FlowHourlyError::Unavailable)?,
            )
        } else {
            None
        };
        #[cfg(debug_assertions)]
        trace.next("commit");
        tx.commit().await.map_err(unavailable)?;
        #[cfg(debug_assertions)]
        trace.finish();
        Ok((report, health))
    }
}
