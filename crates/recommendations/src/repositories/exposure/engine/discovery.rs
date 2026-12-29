//! Same-card co-observation, not ordered navigation or attributed reading.
use super::*;
use std::time::Duration;
use tor_contracts::exposure::ExposureSurface;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DiscoveryCohortCounts {
    pub occurrences: i64,
    pub views: i64,
    pub clicks: i64,
    /// Both accepted bits were present on the same finalized occurrence.
    /// No order is inferred; a click does not require a recorded view.
    pub view_click_pairs: i64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DiscoveryCohortRow {
    pub surface: ExposureSurface,
    pub editorial: bool,
    pub issued_occurrences: i64,
    /// Existing projected totals, not new identity or bot signals.
    pub projected_rendered: i64,
    pub duplicate_bits: i64,
    pub coverage_sufficient: bool,
    /// None for pre-migration or not-yet-finalized occurrences.
    pub finalized: Option<DiscoveryCohortCounts>,
    /// Complete only for retained compact opportunities, never whole-site traffic.
    pub cohort_complete: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DiscoveryHour {
    pub bucket_ms: i64,
    pub settled: bool,
    pub rows: Vec<DiscoveryCohortRow>,
}

impl PgFlowEngine {
    /// Bounded read-only administrator diagnostic; no account or page ID leaves SQL.
    pub async fn discovery_closed_hour(
        &self,
        bucket_ms: i64,
        book_ids: &[i64],
    ) -> Result<DiscoveryHour, ExposureError> {
        if bucket_ms < 0
            || bucket_ms % 3_600_000 != 0
            || book_ids.is_empty()
            || book_ids.len() > manifest::MAX_CARDS
            || book_ids.iter().any(|id| *id <= 0)
        {
            return Err(ExposureError::Invalid);
        }
        tokio::time::timeout(
            Duration::from_millis(950),
            self.discovery_inner(bucket_ms, book_ids),
        )
        .await
        .map_err(|_| ExposureError::Unavailable)?
    }

    async fn discovery_inner(
        &self,
        bucket_ms: i64,
        book_ids: &[i64],
    ) -> Result<DiscoveryHour, ExposureError> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        sqlx::query("SELECT set_config('statement_timeout','750ms',true),set_config('lock_timeout','75ms',true)")
            .execute(&mut *tx).await?;
        let now = clock(&mut tx).await?;
        if bucket_ms < now.saturating_sub(181 * 86_400_000)
            || bucket_ms > now.saturating_sub(3_600_000 + 900_000 + 30_000)
        {
            return Err(ExposureError::Invalid);
        }
        let settled: bool = sqlx::query_scalar(
            "SELECT NOT EXISTS(SELECT 1 FROM public.flow_engine_pages
             WHERE expires_ms >= $1+900000 AND expires_ms < $1+4500000)",
        )
        .bind(bucket_ms)
        .fetch_one(&mut *tx)
        .await?;
        let records = sqlx::query(
            "SELECT surface,campaign_id>0 AS editorial,
                sum(opportunities)::bigint AS issued,
                sum(rendered)::bigint AS rendered,
                sum(duplicate_bits)::bigint AS duplicates,
                sum(finalized_occurrences)::bigint AS finalized,
                sum(finalized_views)::bigint AS views,
                sum(finalized_clicks)::bigint AS clicks,
                sum(view_click_pairs)::bigint AS both
             FROM public.flow_engine_hourly WHERE bucket_ms=$1 AND book_id=ANY($2::bigint[])
             GROUP BY surface,campaign_id>0 ORDER BY surface,editorial",
        )
        .bind(bucket_ms)
        .bind(book_ids)
        .fetch_all(&mut *tx)
        .await?;
        if records.len() > 10 {
            return Err(ExposureError::Unavailable);
        }
        let mut rows = Vec::with_capacity(records.len());
        for row in records {
            let surface: String = row.try_get("surface")?;
            let issued: i64 = row.try_get("issued")?;
            let rendered: i64 = row.try_get("rendered")?;
            let duplicates: i64 = row.try_get("duplicates")?;
            let counts = DiscoveryCohortCounts {
                occurrences: row.try_get("finalized")?,
                views: row.try_get("views")?,
                clicks: row.try_get("clicks")?,
                view_click_pairs: row.try_get("both")?,
            };
            if !valid(issued, counts)
                || !(0..=issued).contains(&rendered)
                || duplicates < 0
                || counts.views > rendered
                || counts.clicks > rendered
            {
                return Err(ExposureError::Unavailable);
            }
            rows.push(DiscoveryCohortRow {
                surface: surface.parse().map_err(|_| ExposureError::Unavailable)?,
                editorial: row.try_get("editorial")?,
                issued_occurrences: issued,
                projected_rendered: rendered,
                duplicate_bits: duplicates,
                coverage_sufficient: settled && coverage_sufficient(issued, rendered),
                finalized: (counts.occurrences > 0).then_some(counts),
                cohort_complete: settled && issued > 0 && issued == counts.occurrences,
            });
        }
        tx.commit().await?;
        Ok(DiscoveryHour {
            bucket_ms,
            settled,
            rows,
        })
    }
}

fn coverage_sufficient(issued: i64, rendered: i64) -> bool {
    use crate::domain::exposure::{MIN_OBSERVED_SAMPLE, MIN_OBSERVER_COVERAGE_PERCENT};
    issued > 0
        && (MIN_OBSERVED_SAMPLE..=issued).contains(&rendered)
        && i128::from(rendered) * 100
            >= i128::from(issued) * i128::from(MIN_OBSERVER_COVERAGE_PERCENT)
}

fn valid(issued: i64, counts: DiscoveryCohortCounts) -> bool {
    (0..=issued).contains(&counts.occurrences)
        && (0..=counts.occurrences).contains(&counts.views)
        && (0..=counts.occurrences).contains(&counts.clicks)
        && (0..=counts.views.min(counts.clicks)).contains(&counts.view_click_pairs)
        && counts.view_click_pairs >= counts.views - (counts.occurrences - counts.clicks)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coverage_requires_both_sample_and_ratio_without_overflow() {
        assert!(!coverage_sufficient(0, 0));
        assert!(!coverage_sufficient(19, 19));
        assert!(!coverage_sufficient(26, 20));
        assert!(coverage_sufficient(25, 20));
        assert!(coverage_sufficient(i64::MAX, i64::MAX));
        assert!(!coverage_sufficient(20, 21));
    }

    #[test]
    fn disjoint_observations_cannot_be_called_a_conversion() {
        let mut counts = DiscoveryCohortCounts {
            occurrences: 2,
            views: 1,
            clicks: 1,
            view_click_pairs: 0,
        };
        assert!(valid(2, counts));
        counts.view_click_pairs = 1;
        assert!(valid(2, counts));
        counts.view_click_pairs = 2;
        assert!(!valid(2, counts));
        counts.view_click_pairs = 0;
        assert!(!valid(1, counts));
        counts.occurrences = 1;
        assert!(!valid(1, counts));
    }
}
