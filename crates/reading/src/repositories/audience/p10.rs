//! Explicit C-owned diagnostic, not a production report switch.
use super::{period, unavailable, AudienceError, PgAudience, ReportTimeout, REPORT_SQL};
use crate::services::audience::{validate_period, AudienceReport};
use sqlx::Row;
use tor_contracts::flow::audience_p10::{AudienceSketch, Scope};

const P10_SQL: &str = concat!(
    include_str!("evidence.sql"),
    include_str!("p10.sql"),
);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct P10PeriodEstimate {
    /// Estimate of distinct accounts in retained verified C facts, not visitors.
    pub unique_readers: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct P10ShadowReport {
    pub exact: AudienceReport,
    pub current: P10PeriodEstimate,
    pub previous: P10PeriodEstimate,
}

impl PgAudience {
    /// Same snapshot, evidence predicate and period boundaries as the exact
    /// report. No account IDs, individual hashes or sketches leave this port.
    /// No writes or automatic calls. Caller must authorize the admin diagnostic.
    pub async fn p10_shadow_report(&self, days: i32) -> Result<P10ShadowReport, AudienceError> {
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
        let ranks = sqlx::query(P10_SQL)
            .bind(days)
            .fetch_all(&mut *tx)
            .await
            .map_err(unavailable)?;
        if ranks.len() != 2 {
            return Err(AudienceError::Unavailable);
        }
        let scope = Scope::new(1, 1).ok_or(AudienceError::Unavailable)?;
        let estimate = |index: usize| -> Result<P10PeriodEstimate, AudienceError> {
            let row = &ranks[index];
            let ordinal: i32 = row.try_get("ordinal").map_err(unavailable)?;
            if ordinal != index as i32 {
                return Err(AudienceError::Unavailable);
            }
            let values: Vec<i32> = row.try_get("ranks").map_err(unavailable)?;
            let sketch = AudienceSketch::from_dense_ranks(scope, &values)
                .ok_or(AudienceError::Unavailable)?;
            let value = sketch.estimate();
            let counts = if index == 0 {
                exact.current.counts
            } else {
                exact.previous.counts
            };
            // Empty exact evidence means unknown audience, not zero visitors.
            if counts.is_some() != (value > 0.0) || !value.is_finite() {
                return Err(AudienceError::Unavailable);
            }
            Ok(P10PeriodEstimate {
                unique_readers: counts.map(|_| value),
            })
        };
        let current = estimate(0)?;
        let previous = estimate(1)?;
        tx.commit().await.map_err(unavailable)?;
        Ok(P10ShadowReport {
            exact,
            current,
            previous,
        })
    }
}
