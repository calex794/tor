//! Shadow readiness and bounded 181-day aggregate retention.
use super::*;
use std::time::Duration;

impl PgFlowEngine {
    pub async fn available(&self) -> bool {
        let check = async {
            let mut tx = self.transaction().await?;
            let installed: bool = sqlx::query_scalar(
                "SELECT (SELECT count(*)=4 FROM public._sqlx_migrations
                    WHERE version IN (202999212200,202999212201,202999212202,202999212203) AND success)
                    AND EXISTS(SELECT 1 FROM public._sqlx_migrations WHERE version=202999219560 AND success)
                    AND to_regclass('public.flow_engine_pages') IS NOT NULL
                    AND to_regclass('public.flow_engine_receipts') IS NOT NULL
                    AND to_regclass('public.flow_engine_hourly') IS NOT NULL
                    AND to_regclass('public.flow_engine_capacity') IS NOT NULL
                    AND to_regclass('public.flow_engine_shadow_links') IS NOT NULL
                    AND to_regclass('public.flow_engine_shadow_hourly') IS NOT NULL
                    AND to_regclass('public.flow_engine_heartbeat_hourly') IS NOT NULL",
            )
            .fetch_one(&mut *tx)
            .await?;
            if !installed {
                return Ok(false);
            }
            let ready: bool =
                sqlx::query_scalar("SELECT count(*)=16 FROM public.flow_engine_capacity")
                    .fetch_one(&mut *tx)
                    .await?;
            tx.commit().await?;
            Ok::<_, ExposureError>(ready)
        };
        matches!(
            tokio::time::timeout(Duration::from_millis(300), check).await,
            Ok(Ok(true))
        )
    }

    /// Never prune a bucket still needed by a retained page (including an
    /// accepted but unprojected receipt after a long outage).
    pub async fn prune_hourly(&self) -> Result<u64, ExposureError> {
        let mut tx = self.transaction().await?;
        let cutoff = clock(&mut tx).await?.saturating_sub(181 * 86_400_000);
        let result = sqlx::query(
            "WITH boundary AS MATERIALIZED (
               SELECT LEAST($1,COALESCE(
                 (SELECT ((expires_ms-900000)/3600000)*3600000
                  FROM public.flow_engine_pages ORDER BY expires_ms,digest LIMIT 1),$1
               )) AS cutoff
             ), expired AS MATERIALIZED (
               SELECT bucket_ms,book_id,surface,campaign_id,slot
               FROM public.flow_engine_hourly WHERE bucket_ms<(SELECT cutoff FROM boundary)
               ORDER BY bucket_ms,book_id,surface,campaign_id,slot LIMIT 1000 FOR UPDATE SKIP LOCKED
             )
             DELETE FROM public.flow_engine_hourly h USING expired e
             WHERE (h.bucket_ms,h.book_id,h.surface,h.campaign_id,h.slot)=
                   (e.bucket_ms,e.book_id,e.surface,e.campaign_id,e.slot)",
        )
        .bind(cutoff)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "WITH boundary AS MATERIALIZED (
               SELECT LEAST($1,COALESCE(
                 (SELECT ((expires_ms-900000)/3600000)*3600000
                  FROM public.flow_engine_pages ORDER BY expires_ms,digest LIMIT 1),$1
               )) AS cutoff
             ), expired AS MATERIALIZED (
               SELECT bucket_ms,book_id,surface,campaign_id,slot
               FROM public.flow_engine_shadow_hourly WHERE bucket_ms<(SELECT cutoff FROM boundary)
               ORDER BY bucket_ms,book_id,surface,campaign_id,slot LIMIT 1000 FOR UPDATE SKIP LOCKED
             )
             DELETE FROM public.flow_engine_shadow_hourly h USING expired e
             WHERE (h.bucket_ms,h.book_id,h.surface,h.campaign_id,h.slot)=
                   (e.bucket_ms,e.book_id,e.surface,e.campaign_id,e.slot)",
        )
        .bind(cutoff)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "WITH boundary AS MATERIALIZED (
               SELECT LEAST($1,COALESCE(
                 (SELECT ((expires_ms-900000)/3600000)*3600000
                  FROM public.flow_engine_pages ORDER BY expires_ms,digest LIMIT 1),$1
               )) AS cutoff
             ), expired AS MATERIALIZED (
               SELECT bucket_ms FROM public.flow_engine_heartbeat_hourly
               WHERE bucket_ms<(SELECT cutoff FROM boundary)
               ORDER BY bucket_ms LIMIT 1000 FOR UPDATE SKIP LOCKED
             )
             DELETE FROM public.flow_engine_heartbeat_hourly h USING expired e
             WHERE h.bucket_ms=e.bucket_ms",
        )
        .bind(cutoff)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(result.rows_affected())
    }
}
