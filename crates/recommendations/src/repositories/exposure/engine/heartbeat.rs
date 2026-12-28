//! Durable page-local bitmap; one new bit per server-clock admission window.
use super::*;
use crate::domain::flow_engine::heartbeat;
use sha2::{Digest, Sha256};

impl PgFlowEngine {
    /// Returns true for a newly committed bit, false for an authenticated replay.
    /// No account lookup or card authorization is inferred from this signal.
    pub async fn append_heartbeat(
        &self,
        keys: &Keyring,
        bytes: &[u8],
        epoch: i64,
    ) -> Result<bool, ExposureError> {
        let frame = heartbeat::decode(bytes).ok_or(ExposureError::Invalid)?;
        let bit = heartbeat::slot_bit(frame.slot).ok_or(ExposureError::Invalid)?;
        let digest: Tag = Sha256::digest(frame.tag).into();
        let mut tx = self.transaction().await?;
        epoch_fence(&mut tx, Some(epoch), false).await?;
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {PAGE_COLUMNS} FROM public.flow_engine_pages WHERE digest=$1 FOR UPDATE"
        )))
        .bind(digest.as_slice())
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(ExposureError::Missing)?;
        let page = Page::read(&row)?;
        let cards = keys
            .authenticate(&frame.tag, &page.witness)
            .ok_or(ExposureError::Invalid)?;
        if cards.len() != page.cards {
            return Err(ExposureError::Unavailable);
        }
        if page.heartbeat_mask & bit != 0 {
            epoch_fence(&mut tx, Some(epoch), true).await?;
            tx.commit().await?;
            return Ok(false);
        }
        let now = clock(&mut tx).await?;
        if !heartbeat::in_window(
            frame.slot,
            page.witness.issued_ms,
            page.witness.expires_ms,
            now,
        ) {
            let earliest = page
                .witness
                .issued_ms
                .saturating_add(i64::from(frame.slot) * heartbeat::SLOT_MS);
            return Err(if now < earliest {
                ExposureError::TooEarly
            } else {
                ExposureError::Expired
            });
        }
        let changed = sqlx::query(
            "UPDATE public.flow_engine_pages SET heartbeat_mask=heartbeat_mask|$2 WHERE digest=$1",
        )
        .bind(digest.as_slice())
        .bind(bit)
        .execute(&mut *tx)
        .await?;
        if changed.rows_affected() != 1 {
            return Err(ExposureError::Unavailable);
        }
        epoch_fence(&mut tx, Some(epoch), true).await?;
        tx.commit().await?;
        Ok(true)
    }
}

/// Fold only observed pages in the existing reap transaction, then erase the
/// page mask. No heartbeat means missing evidence, not zero foreground time.
pub(super) async fn finish(
    tx: &mut Transaction<'_, Postgres>,
    page: &Page,
) -> Result<(), ExposureError> {
    if page.heartbeat_mask == 0 {
        return Ok(());
    }
    let slots = i64::from(page.heartbeat_mask.count_ones());
    let bucket = page.witness.issued_ms / 3_600_000 * 3_600_000;
    sqlx::query(
        "INSERT INTO public.flow_engine_heartbeat_hourly(bucket_ms,observed_pages,observed_slots)
         VALUES($1,1,$2) ON CONFLICT(bucket_ms) DO UPDATE SET
         observed_pages=flow_engine_heartbeat_hourly.observed_pages+1,
         observed_slots=flow_engine_heartbeat_hourly.observed_slots+EXCLUDED.observed_slots",
    )
    .bind(bucket)
    .bind(slots)
    .execute(&mut **tx)
    .await?;
    Ok(())
}
