//! Deferred marker admission; never used by the legacy transport.
use super::*;
use crate::domain::flow_engine::witness::deferred::authenticate_submission;

impl PgFlowEngine {
    /// Atomically materialize a page only while accepting a valid organic packet.
    /// No web route calls this experimental repository entry point yet.
    pub async fn append_deferred_organic(
        &self,
        keys: &Keyring,
        bytes: &[u8],
        actor: Option<i64>,
        epoch: i64,
    ) -> Result<EngineReceipt, ExposureError> {
        let packet = authenticate_submission(keys, bytes, epoch).ok_or(ExposureError::Invalid)?;
        let marker = packet.marker();
        let frame = packet.frame();
        let digest = marker.digest;
        let count = u8::try_from(marker.cards.len()).map_err(|_| ExposureError::Invalid)?;
        let sequence = i16::try_from(frame.sequence).map_err(|_| ExposureError::Invalid)?;
        let manifest = manifest::pack(&marker.cards).map_err(|_| ExposureError::Invalid)?;
        let mut tx = self.transaction().await?;
        epoch_fence(&mut tx, Some(epoch), false).await?;
        let page = match locked_page(&mut tx, digest).await? {
            Some(page) => page,
            None => {
                if !packet.permits_new_admission_at(clock(&mut tx).await?) {
                    return Err(ExposureError::Expired);
                }
                let shard = i16::from(digest[0] % 16);
                let created = sqlx::query(
                    "INSERT INTO public.flow_engine_pages
                        (digest,shard,key_id,nonce,manifest,cards,issued_ms,expires_ms)
                     VALUES ($1,$2,$3,$4,$5,$6,$7,$8) ON CONFLICT (digest) DO NOTHING",
                )
                .bind(digest.as_slice())
                .bind(shard)
                .bind(i64::from(marker.key_id))
                .bind(marker.nonce.as_slice())
                .bind(&manifest)
                .bind(i16::from(count))
                .bind(marker.issued_ms)
                .bind(marker.expires_ms)
                .execute(&mut *tx)
                .await?;
                if created.rows_affected() != 0 {
                    let reserved = sqlx::query(
                        "UPDATE public.flow_engine_capacity SET live_cards=live_cards+$2
                         WHERE shard=$1 AND live_cards+$2<=6250",
                    )
                    .bind(shard)
                    .bind(i16::from(count))
                    .execute(&mut *tx)
                    .await?;
                    if reserved.rows_affected() != 1 {
                        return Err(ExposureError::Capacity);
                    }
                }
                locked_page(&mut tx, digest)
                    .await?
                    .ok_or(ExposureError::Unavailable)?
            }
        };
        if page.cards != usize::from(count)
            || page.witness.key_id != marker.key_id
            || page.witness.nonce != marker.nonce
            || page.witness.issued_ms != marker.issued_ms
            || page.witness.expires_ms != marker.expires_ms
            || page.witness.manifest != manifest
        {
            return Err(ExposureError::Invalid);
        }
        if let Some(old) = sqlx::query(
            "SELECT request_digest,rendered,viewed,clicked FROM public.flow_engine_receipts
             WHERE page=$1 AND sequence=$2",
        )
        .bind(digest.as_slice())
        .bind(sequence)
        .fetch_optional(&mut *tx)
        .await?
        {
            let receipt = if fixed::<32>(&old, "request_digest")? == frame.request_digest {
                EngineReceipt::Existing(masks(&old)?)
            } else {
                EngineReceipt::Conflict
            };
            epoch_fence(&mut tx, Some(epoch), true).await?;
            tx.commit().await?;
            return Ok(receipt);
        }
        let stamp = reserve_receipt(&mut tx, &page).await?;
        let ids: Vec<_> = marker.cards.iter().map(|card| card.book_id).collect();
        let permitted = allowed(&mut tx, &ids, actor).await?;
        let mut accepted = frame.masks.map(|mask| mask & permitted);
        accepted[1] &= frame
            .views_within_age(packet.frame_bytes(), count, stamp - marker.issued_ms)
            .ok_or(ExposureError::Invalid)?;
        let receipt = Accepted {
            sequence,
            request: frame.request_digest,
            masks: accepted,
            stamp,
        };
        persist(&mut tx, &page, &receipt).await?;
        epoch_fence(&mut tx, Some(epoch), true).await?;
        tx.commit().await?;
        Ok(EngineReceipt::Stored(accepted))
    }
}

async fn locked_page(
    tx: &mut Transaction<'_, Postgres>,
    digest: Tag,
) -> Result<Option<Page>, ExposureError> {
    let row = sqlx::query(sqlx::AssertSqlSafe(format!(
        "SELECT {PAGE_COLUMNS} FROM public.flow_engine_pages WHERE digest=$1 FOR UPDATE"
    )))
    .bind(digest.as_slice())
    .fetch_optional(&mut **tx)
    .await?;
    row.as_ref().map(Page::read).transpose()
}
