use super::*;
use crate::domain::{flow_engine::audience::project_admitted, reach_sketch::ReachSketch};
use std::collections::BTreeMap;

impl PgFlowEngine {
    /// Preserve the one-page interface for explicit callers and diagnostics.
    pub async fn project_next(&self) -> Result<bool, ExposureError> {
        self.project_bounded(1).await
    }

    /// One bounded transaction for up to eight pages and 64 receipts.
    /// Accepted receipts survive epoch loss and are not reauthorized.
    pub async fn project_batch(&self) -> Result<bool, ExposureError> {
        self.project_bounded(8).await
    }

    async fn project_bounded(&self, limit: i64) -> Result<bool, ExposureError> {
        let mut tx = self.transaction().await?;
        let projected = Self::project_locked(&mut tx, limit).await?;
        if projected.is_some() {
            tx.commit().await?;
        }
        Ok(projected.is_some())
    }

    /// Compose one exact page projection with a caller-owned transaction.
    /// The caller must roll back on every error and commit only after all
    /// companion writes succeed. No identity admission or runtime switch.
    #[doc(hidden)]
    pub async fn project_next_in_transaction(
        tx: &mut Transaction<'_, Postgres>,
    ) -> Result<Option<Tag>, ExposureError> {
        Self::configure_transaction(tx).await?;
        Self::project_locked(tx, 1).await
    }

    // The production batch and the single-page witness share all SQL,
    // grouping, lock ordering and checkpoint updates.
    async fn project_locked(
        tx: &mut Transaction<'_, Postgres>,
        limit: i64,
    ) -> Result<Option<Tag>, ExposureError> {
        let rows = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {PAGE_COLUMNS} FROM public.flow_engine_pages
             WHERE NOT opportunities_applied OR pending_count>0
             ORDER BY issued_ms,digest LIMIT $1 FOR UPDATE SKIP LOCKED"
        )))
        .bind(limit)
        .fetch_all(&mut **tx)
        .await?;
        if rows.is_empty() {
            return Ok(None);
        }
        let pages = rows.iter().map(Page::read).collect::<Result<Vec<_>, _>>()?;
        let first = pages[0].witness.digest;
        let digests: Vec<Vec<u8>> = pages
            .iter()
            .map(|page| page.witness.digest.to_vec())
            .collect();
        // Page locks already fence admission. Keep the original eight-receipt
        // per-page bound, and retain admission order inside each page.
        let rows = sqlx::query(
            "SELECT d.digest,r.sequence,r.rendered,r.viewed,r.clicked,r.reach_claim
             FROM unnest($1::bytea[]) AS d(digest)
             CROSS JOIN LATERAL (
                 SELECT sequence,rendered,viewed,clicked,ordinal,reach_claim
                 FROM public.flow_engine_receipts
                 WHERE page=d.digest AND NOT applied ORDER BY ordinal LIMIT 8 FOR UPDATE
             ) r ORDER BY d.digest,r.ordinal",
        )
        .bind(&digests)
        .fetch_all(&mut **tx)
        .await?;
        let mut by_page: BTreeMap<Tag, Vec<PgRow>> = BTreeMap::new();
        for row in rows {
            by_page.entry(fixed(&row, "digest")?).or_default().push(row);
        }
        let mut rollups: BTreeMap<i64, (Vec<CardObservation>, Vec<Counts>)> = BTreeMap::new();
        let mut reach = Vec::new();
        let mut receipt_pages = Vec::new();
        let mut sequences = Vec::new();
        let mut applied_counts = Vec::new();
        let mut rendered = Vec::new();
        let mut viewed = Vec::new();
        let mut clicked = Vec::new();
        let mut released: BTreeMap<i16, i64> = BTreeMap::new();
        for page in pages {
            let cards = page.manifest()?;
            let digest = page.witness.digest;
            let rows = by_page.remove(&digest).unwrap_or_default();
            let receipts = rows.iter().map(masks).collect::<Result<Vec<_>, _>>()?;
            let applied = i16::try_from(rows.len()).map_err(|_| ExposureError::Unavailable)?;
            if applied != page.pending.min(8) {
                return Err(ExposureError::Unavailable);
            }
            let mut identified = false;
            for row in &rows {
                identified |= row.try_get::<Option<&[u8]>, _>("reach_claim")?.is_some();
            }
            let result = if identified {
                let mut admitted = Vec::with_capacity(rows.len());
                for (row, mask) in rows.iter().zip(receipts) {
                    let claim = row
                        .try_get::<Option<&[u8]>, _>("reach_claim")?
                        .map(ReachSketch::decode)
                        .transpose()
                        .map_err(|_| ExposureError::Unavailable)?;
                    admitted.push((mask, claim));
                }
                let mut projected = project_admitted(
                    page.witness.issued_ms,
                    &cards,
                    page.masks,
                    !page.registered,
                    &admitted,
                )?;
                let result = projection::Projection {
                    masks: projected.exact.masks,
                    deltas: std::mem::take(&mut projected.exact.deltas),
                };
                reach.push(projected);
                result
            } else {
                projection::project(page.cards, page.masks, !page.registered, &receipts)?
            };
            let bucket = page.witness.issued_ms - page.witness.issued_ms % 3_600_000;
            let (batch_cards, batch_deltas) = rollups.entry(bucket).or_default();
            batch_cards.extend(cards);
            batch_deltas.extend(result.deltas);
            for row in &rows {
                receipt_pages.push(digest.to_vec());
                sequences.push(row.try_get::<i16, _>("sequence")?);
            }
            applied_counts.push(applied);
            rendered.push(result.masks[0].to_le_bytes().to_vec());
            viewed.push(result.masks[1].to_le_bytes().to_vec());
            clicked.push(result.masks[2].to_le_bytes().to_vec());
            if applied > 0 {
                *released.entry(page.shard).or_default() += i64::from(applied);
            }
        }
        if !by_page.is_empty() {
            return Err(ExposureError::Unavailable);
        }
        // Group the same hourly keys across pages, rather than rewriting the
        // same aggregate once per page. Buckets and keys stay ordered.
        for (bucket, (cards, deltas)) in rollups {
            rollup::apply(tx, bucket, &cards, &deltas).await?;
        }
        if !reach.is_empty() {
            Self::write_reach(tx, &reach, true).await?;
        }
        if !sequences.is_empty() {
            let updated = sqlx::query(
                "UPDATE public.flow_engine_receipts r SET applied=true,reach_claim=NULL
                 FROM unnest($1::bytea[],$2::smallint[]) x(page,sequence)
                 WHERE (r.page,r.sequence)=(x.page,x.sequence) AND NOT r.applied",
            )
            .bind(&receipt_pages)
            .bind(&sequences)
            .execute(&mut **tx)
            .await?;
            if updated.rows_affected() != sequences.len() as u64 {
                return Err(ExposureError::Unavailable);
            }
        }
        let updated = sqlx::query(
            "UPDATE public.flow_engine_pages p SET opportunities_applied=true,
             pending_count=p.pending_count-x.applied,rendered=x.r,viewed=x.v,clicked=x.c
             FROM unnest($1::bytea[],$2::smallint[],$3::bytea[],$4::bytea[],$5::bytea[])
               x(digest,applied,r,v,c) WHERE p.digest=x.digest",
        )
        .bind(&digests)
        .bind(&applied_counts)
        .bind(&rendered)
        .bind(&viewed)
        .bind(&clicked)
        .execute(&mut **tx)
        .await?;
        if updated.rows_affected() != digests.len() as u64 {
            return Err(ExposureError::Unavailable);
        }
        if !released.is_empty() {
            let (shards, counts): (Vec<_>, Vec<_>) = released.into_iter().unzip();
            // Only counters change: do not conflict with the KEY SHARE
            // taken by an independent page's foreign-key check. Writers
            // still serialize on the same ordered set of shard rows.
            let locked: Vec<i16> = sqlx::query_scalar(
                "SELECT shard FROM public.flow_engine_capacity
                 WHERE shard=ANY($1::smallint[]) ORDER BY shard FOR NO KEY UPDATE",
            )
            .bind(&shards)
            .fetch_all(&mut **tx)
            .await?;
            if locked != shards {
                return Err(ExposureError::Unavailable);
            }
            let updated = sqlx::query(
                "UPDATE public.flow_engine_capacity c
                 SET pending_receipts=c.pending_receipts-x.n
                 FROM unnest($1::smallint[],$2::bigint[]) x(shard,n)
                 WHERE c.shard=x.shard AND c.pending_receipts>=x.n",
            )
            .bind(&shards)
            .bind(&counts)
            .execute(&mut **tx)
            .await?;
            if updated.rows_affected() != shards.len() as u64 {
                return Err(ExposureError::Unavailable);
            }
        }
        Ok(Some(first))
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
