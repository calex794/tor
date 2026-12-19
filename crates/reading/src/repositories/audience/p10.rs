//! Explicit C-owned diagnostic, not a production report switch.
use super::{period, unavailable, AudienceError, PgAudience, ReportTimeout, REPORT_SQL};
use crate::services::audience::{validate_period, AudienceReport};
use sqlx::Row;
use tor_contracts::flow::{
    audience_p10::Scope,
    reach_sketch::{ReachSketch, DEFAULT_REACH_PRECISION},
};

const REACH_SQL: &str = concat!(include_str!("evidence.sql"), include_str!("p10.sql"),);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReachPeriodEstimate {
    /// Estimate of distinct accounts in retained verified C facts, not visitors.
    pub unique_readers: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ReachShadowReport {
    pub exact: AudienceReport,
    pub current: ReachPeriodEstimate,
    pub previous: ReachPeriodEstimate,
}

pub type P10PeriodEstimate = ReachPeriodEstimate;
pub type P10ShadowReport = ReachShadowReport;

impl PgAudience {
    /// Default p8 resource-first diagnostic; no automatic report switch.
    pub async fn reach_shadow_report(&self, days: i32) -> Result<ReachShadowReport, AudienceError> {
        self.reach_report_at_precision(days, DEFAULT_REACH_PRECISION)
            .await
    }

    /// Explicit p10 comparison using the identical shared HLL algorithm.
    pub async fn p10_shadow_report(&self, days: i32) -> Result<P10ShadowReport, AudienceError> {
        self.reach_report_at_precision(days, 10).await
    }

    /// Same snapshot, evidence predicate and period boundaries as the exact
    /// report. No account IDs, individual hashes or sketches leave this port.
    /// No writes or automatic calls. Caller must authorize the admin diagnostic.
    async fn reach_report_at_precision(
        &self,
        days: i32,
        precision: u8,
    ) -> Result<ReachShadowReport, AudienceError> {
        validate_period(days)?;
        let mut tx = self.begin_report(ReportTimeout::StatementAndLock).await?;
        let rows = sqlx::query(REPORT_SQL)
            .bind(days)
            .fetch_all(&mut *tx)
            .await
            .map_err(unavailable)?;
        if rows.len() != 2 {
            return Err(AudienceError::Unavailable);
        }
        let exact = AudienceReport {
            days,
            measured_at_utc: rows[0].try_get("measured_at").map_err(unavailable)?,
            current: period(&rows[0])?,
            previous: period(&rows[1])?,
        };
        let ranks = sqlx::query(REACH_SQL)
            .bind(days)
            .bind(i32::from(precision))
            .fetch_all(&mut *tx)
            .await
            .map_err(unavailable)?;
        if ranks.len() != 2 {
            return Err(AudienceError::Unavailable);
        }
        let scope = Scope::new(1, 1).ok_or(AudienceError::Unavailable)?;
        let estimate = |index: usize| -> Result<ReachPeriodEstimate, AudienceError> {
            let row = &ranks[index];
            let ordinal: i32 = row.try_get("ordinal").map_err(unavailable)?;
            if ordinal != index as i32 {
                return Err(AudienceError::Unavailable);
            }
            let values: Vec<i32> = row.try_get("ranks").map_err(unavailable)?;
            let sketch = ReachSketch::from_ranks(precision, scope.domain(), &values)
                .map_err(|_| AudienceError::Unavailable)?;
            let value = sketch.estimate().ok_or(AudienceError::Unavailable)?;
            let counts = if index == 0 {
                exact.current.counts
            } else {
                exact.previous.counts
            };
            // Empty exact evidence means unknown audience, not zero visitors.
            if counts.is_some() != (value > 0.0) || !value.is_finite() {
                return Err(AudienceError::Unavailable);
            }
            Ok(ReachPeriodEstimate {
                unique_readers: counts.map(|_| value),
            })
        };
        let current = estimate(0)?;
        let previous = estimate(1)?;
        tx.commit().await.map_err(unavailable)?;
        Ok(ReachShadowReport {
            exact,
            current,
            previous,
        })
    }
}
