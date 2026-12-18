use super::*;

impl PgFlowEngine {
    /// One bounded page per transaction; multiple workers may safely compete.
    /// Accepted receipts survive epoch loss and are not reauthorized during projection.
    pub async fn project_next(&self) -> Result<bool, ExposureError> {
        let mut tx = self.transaction().await?;
        let projected = Self::project_locked(&mut tx).await?;
        if projected.is_some() {
            tx.commit().await?;
        }
        Ok(projected.is_some())
    }

    /// Compose the existing exact projection with a caller-owned transaction.
    /// The caller must roll back on every error and commit only after all
    /// companion writes succeed. No identity admission or runtime switch.
    #[doc(hidden)]
    pub async fn project_next_in_transaction(
        tx: &mut Transaction<'_, Postgres>,
    ) -> Result<Option<Tag>, ExposureError> {
        Self::configure_transaction(tx).await?;
        Self::project_locked(tx).await
    }

    async fn project_locked(
        tx: &mut Transaction<'_, Postgres>,
    ) -> Result<Option<Tag>, ExposureError> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {PAGE_COLUMNS} FROM public.flow_engine_pages
             WHERE NOT opportunities_applied OR pending_count>0
             ORDER BY issued_ms,digest LIMIT 1 FOR UPDATE SKIP LOCKED"
        )))
        .fetch_optional(&mut **tx)
        .await?;
        let Some(row) = row else {
            return Ok(None);
        };
        let page = Page::read(&row)?;
        let cards = page.manifest()?;
        let digest = page.witness.digest;
        let rows = sqlx::query(
            "SELECT sequence,rendered,viewed,clicked FROM public.flow_engine_receipts
             WHERE page=$1 AND NOT applied ORDER BY ordinal LIMIT 8 FOR UPDATE",
        )
        .bind(digest.as_slice())
        .fetch_all(&mut **tx)
        .await?;
        let receipts = rows.iter().map(masks).collect::<Result<Vec<_>, _>>()?;
        let sequences = rows
            .iter()
            .map(|r| r.try_get::<i16, _>("sequence"))
            .collect::<Result<Vec<_>, _>>()?;
        let applied = i16::try_from(sequences.len()).map_err(|_| ExposureError::Unavailable)?;
        if applied != page.pending.min(8) {
            return Err(ExposureError::Unavailable);
        }
        let result = projection::project(page.cards, page.masks, !page.registered, &receipts)?;
        rollup::apply(tx, page.witness.issued_ms, &cards, &result.deltas).await?;
        let updated = sqlx::query(
            "UPDATE public.flow_engine_receipts SET applied=true WHERE page=$1
             AND sequence=ANY($2::smallint[]) AND NOT applied",
        )
        .bind(digest.as_slice())
        .bind(&sequences)
        .execute(&mut **tx)
        .await?;
        if updated.rows_affected()
            != u64::try_from(applied).map_err(|_| ExposureError::Unavailable)?
        {
            return Err(ExposureError::Unavailable);
        }
        sqlx::query(
            "UPDATE public.flow_engine_pages SET opportunities_applied=true,pending_count=pending_count-$2,
             rendered=$3,viewed=$4,clicked=$5 WHERE digest=$1",
        )
        .bind(digest.as_slice()).bind(applied)
        .bind(result.masks[0].to_le_bytes().as_slice()).bind(result.masks[1].to_le_bytes().as_slice())
        .bind(result.masks[2].to_le_bytes().as_slice()).execute(&mut **tx).await?;
        if applied > 0 {
            let released = sqlx::query(
                "UPDATE public.flow_engine_capacity SET pending_receipts=pending_receipts-$2 WHERE shard=$1",
            )
            .bind(page.shard).bind(i64::from(applied)).execute(&mut **tx).await?;
            if released.rows_affected() != 1 {
                return Err(ExposureError::Unavailable);
            }
        }
        Ok(Some(digest))
    }

    /// Receipt grace is explicit, not an implicit runtime default. The page
    /// lock fences admission and projection; pending receipts are never erased.
    pub async fn reap_next(&self, grace_ms: i64) -> Result<bool, ExposureError> {
        if !(30_000..=86_400_000).contains(&grace_ms) {
            return Err(ExposureError::Invalid);
        }
        let mut tx = self.transaction().await?;
        let cutoff = clock(&mut tx).await?.saturating_sub(grace_ms);
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {PAGE_COLUMNS} FROM public.flow_engine_pages
             WHERE expires_ms<=$1 AND opportunities_applied AND pending_count=0
             ORDER BY expires_ms,digest LIMIT 1 FOR UPDATE SKIP LOCKED"
        )))
        .bind(cutoff)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(row) = row else {
            return Ok(false);
        };
        let page = Page::read(&row)?;
        let cards = page.manifest()?;
        let digest = page.witness.digest;
        let pending: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM public.flow_engine_receipts WHERE page=$1 AND NOT applied)",
        )
        .bind(digest.as_slice()).fetch_one(&mut *tx).await?;
        if pending {
            return Err(ExposureError::Unavailable);
        }
        rollup::finalize(&mut tx, page.witness.issued_ms, &cards, page.masks).await?;
        cohort::finish(&mut tx, &page).await?;
        heartbeat::finish(&mut tx, &page).await?;
        sqlx::query("DELETE FROM public.flow_engine_receipts WHERE page=$1")
            .bind(digest.as_slice())
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM public.flow_engine_pages WHERE digest=$1")
            .bind(digest.as_slice())
            .execute(&mut *tx)
            .await?;
        let released = sqlx::query(
            "UPDATE public.flow_engine_capacity SET live_cards=live_cards-$2 WHERE shard=$1",
        )
        .bind(page.shard)
        .bind(i64::try_from(page.cards).map_err(|_| ExposureError::Unavailable)?)
        .execute(&mut *tx)
        .await?;
        if released.rows_affected() != 1 {
            return Err(ExposureError::Unavailable);
        }
        tx.commit().await?;
        Ok(true)
    }
}
