//! A bounded projection completion witness, not a coverage or retention report.
use super::*;

impl PgFlowEngine {
    /// Call after ingress is drained. Skipped locks or an empty work poll
    /// alone cannot prove that the durable queue has no outstanding work.
    pub async fn projection_is_clear(&self) -> Result<bool, ExposureError> {
        let mut tx = self.transaction().await?;
        let clear = sqlx::query_scalar(
            "SELECT NOT (EXISTS (
                 SELECT 1 FROM public.flow_engine_pages
                 WHERE NOT opportunities_applied OR pending_count>0
             ) OR EXISTS (
                 SELECT 1 FROM public.flow_engine_receipts WHERE NOT applied
             ) OR EXISTS (
                 SELECT 1 FROM public.flow_engine_capacity WHERE pending_receipts>0
             ))",
        )
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(clear)
    }
}
