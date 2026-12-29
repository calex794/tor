//! Closed-hour diagnostic for explicitly scoped book keys. Not coverage evidence.
use super::*;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShadowHourComparison {
    pub matching_keys: i64,
    pub differing_keys: i64,
    pub legacy_only: i64,
    pub compact_only: i64,
    pub legacy_replayed: i64,
    pub compact_duplicate_bits: i64,
    /// Neither journal retains a proof in the compared hour. This says
    /// nothing about missing issuance, browser callbacks or shadow selection.
    pub settled: bool,
}

impl PgFlowEngine {
    /// Compare only equal-semantic counts. Identical request replay and legacy
    /// per-card replay are intentionally separate metrics, never silently equal.
    pub async fn compare_closed_hour(
        &self,
        bucket_ms: i64,
        book_ids: &[i64],
    ) -> Result<ShadowHourComparison, ExposureError> {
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
            self.compare_inner(bucket_ms, book_ids),
        )
        .await
        .map_err(|_| ExposureError::Unavailable)?
    }

    async fn compare_inner(
        &self,
        bucket_ms: i64,
        book_ids: &[i64],
    ) -> Result<ShadowHourComparison, ExposureError> {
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
            "WITH legacy AS MATERIALIZED (
               SELECT * FROM public.flow_observation_hourly
               WHERE bucket=to_timestamp($1::bigint::double precision/1000)
                 AND book_id=ANY($2::bigint[])
             ), compact AS MATERIALIZED (
               SELECT * FROM public.flow_engine_hourly
               WHERE bucket_ms=$1 AND book_id=ANY($2::bigint[])
             ), compared AS (
               SELECT l.book_id IS NOT NULL AS old_present,c.book_id IS NOT NULL AS new_present,
                 (l.opportunities,l.rendered,l.views,l.clicks,l.expired_unobserved)
                   IS NOT DISTINCT FROM
                 (c.opportunities,c.rendered,c.views,c.clicks,c.expired_unobserved) AS equal_counts,
                 l.replayed,c.duplicate_bits
               FROM legacy l FULL JOIN compact c USING(book_id,surface,campaign_id,slot)
             )
             SELECT count(*) FILTER(WHERE old_present AND new_present AND equal_counts) AS matching,
               count(*) FILTER(WHERE old_present AND new_present AND NOT equal_counts) AS differing,
               count(*) FILTER(WHERE old_present AND NOT new_present) AS legacy_only,
               count(*) FILTER(WHERE new_present AND NOT old_present) AS compact_only,
               COALESCE(sum(replayed),0)::bigint AS replayed,
               COALESCE(sum(duplicate_bits),0)::bigint AS duplicates,
               NOT EXISTS(SELECT 1 FROM public.flow_observation_proofs
                 WHERE bucket=to_timestamp($1::bigint::double precision/1000)
                   AND book_id=ANY($2::bigint[]))
               AND NOT EXISTS(SELECT 1 FROM public.flow_engine_pages
                 WHERE expires_ms >= $1+900000 AND expires_ms < $1+4500000) AS settled
             FROM compared",
        )
        .bind(bucket_ms)
        .bind(book_ids)
        .fetch_one(&mut *tx)
        .await?;
        let comparison = ShadowHourComparison {
            matching_keys: row.try_get("matching")?,
            differing_keys: row.try_get("differing")?,
            legacy_only: row.try_get("legacy_only")?,
            compact_only: row.try_get("compact_only")?,
            legacy_replayed: row.try_get("replayed")?,
            compact_duplicate_bits: row.try_get("duplicates")?,
            settled: row.try_get("settled")?,
        };
        tx.commit().await?;
        Ok(comparison)
    }
}
