//! Aggregate matched-cohort evidence, not proof of whole-site measurement.
use super::*;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShadowCohortSummary {
    pub selected: i64,
    pub matched: i64,
    pub missing: i64,
    pub boundary: i64,
    pub mismatched: i64,
    pub legacy_opportunities: i64,
    pub legacy_rendered: i64,
    pub legacy_views: i64,
    pub legacy_clicks: i64,
    pub compact_rendered: i64,
    pub compact_views: i64,
    pub compact_clicks: i64,
    pub settled: bool,
}

impl PgFlowEngine {
    pub async fn cohort_closed_hour(
        &self,
        bucket_ms: i64,
        book_ids: &[i64],
    ) -> Result<ShadowCohortSummary, ExposureError> {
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
            self.cohort_inner(bucket_ms, book_ids),
        )
        .await
        .map_err(|_| ExposureError::Unavailable)?
    }

    async fn cohort_inner(
        &self,
        bucket_ms: i64,
        book_ids: &[i64],
    ) -> Result<ShadowCohortSummary, ExposureError> {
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
        let row = sqlx::query(
            "SELECT COALESCE(sum(selected),0)::bigint AS selected,
               COALESCE(sum(matched),0)::bigint AS matched,COALESCE(sum(missing),0)::bigint AS missing,
               COALESCE(sum(boundary),0)::bigint AS boundary,COALESCE(sum(mismatched),0)::bigint AS mismatched,
               COALESCE(sum(legacy_rendered),0)::bigint AS legacy_rendered,
               COALESCE(sum(legacy_views),0)::bigint AS legacy_views,
               COALESCE(sum(legacy_clicks),0)::bigint AS legacy_clicks,
               COALESCE(sum(compact_rendered),0)::bigint AS compact_rendered,
               COALESCE(sum(compact_views),0)::bigint AS compact_views,
               COALESCE(sum(compact_clicks),0)::bigint AS compact_clicks,
               (SELECT COALESCE(sum(opportunities),0)::bigint FROM public.flow_observation_hourly
                WHERE bucket=to_timestamp($1::bigint::double precision/1000)
                  AND book_id=ANY($2::bigint[])) AS legacy_opportunities,
               NOT EXISTS(SELECT 1 FROM public.flow_engine_pages
                 WHERE expires_ms >= $1+900000 AND expires_ms < $1+4500000) AS settled
             FROM public.flow_engine_shadow_hourly WHERE bucket_ms=$1 AND book_id=ANY($2::bigint[])",
        )
        .bind(bucket_ms)
        .bind(book_ids)
        .fetch_one(&mut *tx)
        .await?;
        let summary = ShadowCohortSummary {
            selected: row.try_get("selected")?,
            matched: row.try_get("matched")?,
            missing: row.try_get("missing")?,
            boundary: row.try_get("boundary")?,
            mismatched: row.try_get("mismatched")?,
            legacy_opportunities: row.try_get("legacy_opportunities")?,
            legacy_rendered: row.try_get("legacy_rendered")?,
            legacy_views: row.try_get("legacy_views")?,
            legacy_clicks: row.try_get("legacy_clicks")?,
            compact_rendered: row.try_get("compact_rendered")?,
            compact_views: row.try_get("compact_views")?,
            compact_clicks: row.try_get("compact_clicks")?,
            settled: row.try_get("settled")?,
        };
        tx.commit().await?;
        Ok(summary)
    }
}
