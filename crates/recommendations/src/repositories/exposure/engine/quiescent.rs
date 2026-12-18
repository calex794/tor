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

impl PgFlowEngine {
    /// A snapshot audit, never an automatic repair of accepted evidence.
    pub async fn capacity_reconciled(&self) -> Result<bool, ExposureError> {
        let mut tx = self.transaction().await?;
        let reconciled: bool = sqlx::query_scalar(
            "WITH page_counts AS (
               SELECT shard,sum(cards)::bigint AS cards,sum(pending_count)::bigint AS pending
               FROM public.flow_engine_pages GROUP BY shard
             ), receipt_counts AS (
               SELECT p.shard,count(*) AS pending FROM public.flow_engine_receipts r
               JOIN public.flow_engine_pages p ON p.digest=r.page WHERE NOT r.applied GROUP BY p.shard
             )
             SELECT count(*)=16 AND COALESCE(bool_and(
               c.live_cards=COALESCE(p.cards,0) AND c.pending_receipts=COALESCE(p.pending,0)
               AND c.pending_receipts=COALESCE(r.pending,0)),false)
             FROM public.flow_engine_capacity c
             LEFT JOIN page_counts p USING(shard) LEFT JOIN receipt_counts r USING(shard)",
        )
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(reconciled)
    }
}
