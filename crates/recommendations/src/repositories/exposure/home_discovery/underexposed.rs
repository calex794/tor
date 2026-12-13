//! Shared, refresh-only discovery scope. Aggregate the settled period once,
//! not once per reader or per candidate. No individual observation history.
use super::{HomeDiscoveryObservation, HomeDiscoverySnapshot, MAX_BOOKS};
use crate::domain::exposure::{
    ExposureError, LOW_CONFIRMED_VIEWS, MIN_OBSERVED_SAMPLE, MIN_OBSERVER_COVERAGE_PERCENT,
};
use crate::repositories::exposure::{
    home_pacing::qualify, report::limits, PgExposure, PgExposureHealth,
};
use std::time::Duration;

/// Exact refresh query for PostgreSQL acceptance. The hourly aggregate's
/// primary key starts with bucket; no scan of every catalogue book is needed.
const LOW_EXPOSURE_SQL: &str = "
    WITH qualified AS MATERIALIZED (
      SELECT h.book_id,sum(h.opportunities) AS opportunities,
             sum(h.rendered) AS rendered,sum(h.views) AS views
      FROM flow_observation_hourly h
      WHERE h.surface='home' AND h.campaign_id=0 AND h.slot=''
        AND h.bucket>=to_timestamp(($1::bigint-86400)::double precision)
        AND h.bucket<to_timestamp($1::bigint::double precision)
      GROUP BY h.book_id
      HAVING sum(h.opportunities)>0 AND sum(h.rendered)>=$2::bigint
        AND sum(h.rendered)<=sum(h.opportunities)
        AND sum(h.rendered)*100>=sum(h.opportunities)*$3::bigint
        AND sum(h.views)>=0 AND sum(h.views)<$4::bigint
        AND sum(h.views)<=sum(h.rendered)
    )
    SELECT q.book_id,q.opportunities::bigint,q.rendered::bigint,q.views::bigint
    FROM qualified q JOIN rec_materializable_books b ON b.id=q.book_id
    WHERE b.access_level='basic'
    ORDER BY md5(q.book_id::text||':'||($1::bigint/3600)::text),q.book_id
    LIMIT $5";

impl PgExposure {
    /// At most 512 confirmed low-exposure basic books; rotate the bounded
    /// candidate scope each closed hour, rather than always selecting lowest IDs.
    /// The caller still owes current ACL, free publication and reader relevance.
    pub async fn home_underexposed_snapshot(&self) -> Result<HomeDiscoverySnapshot, ExposureError> {
        tokio::time::timeout(
            Duration::from_millis(950),
            self.home_underexposed_snapshot_inner(),
        )
        .await
        .map_err(|_| ExposureError::Unavailable)?
    }

    async fn home_underexposed_snapshot_inner(
        &self,
    ) -> Result<HomeDiscoverySnapshot, ExposureError> {
        let mut tx = self.pool.begin().await?;
        limits(&mut tx).await?;
        let (checked_at_epoch, until_epoch): (i64, i64) = sqlx::query_as(
            "SELECT floor(extract(epoch FROM now()))::bigint,
                    floor((extract(epoch FROM now())-900)/3600)::bigint*3600",
        )
        .fetch_one(&mut *tx)
        .await?;
        let health = PgExposureHealth::report_in(&mut tx, 1, until_epoch).await?;
        let healthy = health.current.complete(1);
        let mut rows = Vec::new();
        if healthy {
            let counts: Vec<(i64, i64, i64, i64)> = sqlx::query_as(LOW_EXPOSURE_SQL)
                .bind(until_epoch)
                .bind(MIN_OBSERVED_SAMPLE)
                .bind(MIN_OBSERVER_COVERAGE_PERCENT)
                .bind(LOW_CONFIRMED_VIEWS)
                .bind(i64::try_from(MAX_BOOKS).map_err(|_| ExposureError::Unavailable)?)
                .fetch_all(&mut *tx)
                .await?;
            for (book_id, opportunities, rendered, views) in counts {
                let row = HomeDiscoveryObservation {
                    book_id,
                    observed_views: qualify(Some(opportunities), Some(rendered), Some(views)),
                };
                if !row.is_underexposed() {
                    return Err(ExposureError::Unavailable);
                }
                rows.push(row);
            }
        }
        tx.commit().await?;
        Ok(HomeDiscoverySnapshot {
            checked_at_epoch,
            until_epoch,
            healthy,
            rows,
        })
    }
}
