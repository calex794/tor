use super::*;
use crate::repositories::feedback::discovery::ACTOR_DISCOVERY_CTE;
use sha2::{Digest, Sha256};

impl PgFlowEngine {
    /// Initial organic-only integration. Mixed manifests are rejected until
    /// the real web editorial guard is connected. A tag is released after COMMIT.
    pub async fn register_organic(
        &self,
        keys: &Keyring,
        cards: &[CardObservation],
        epoch: i64,
    ) -> Result<Tag, ExposureError> {
        if cards.is_empty()
            || cards.len() > manifest::MAX_CARDS
            || cards
                .iter()
                .any(|card| !card.valid() || card.editorial.is_some())
        {
            return Err(ExposureError::Invalid);
        }
        let count = i16::try_from(cards.len()).map_err(|_| ExposureError::Invalid)?;
        let mut tx = self.transaction().await?;
        epoch_fence(&mut tx, Some(epoch), false).await?;
        let ids: Vec<_> = cards.iter().map(|card| card.book_id).collect();
        let eligible: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM unnest($1::bigint[]) AS x(book_id)
             WHERE (SELECT true FROM rec_materializable_books b WHERE b.id=x.book_id LIMIT 1) IS TRUE",
        )
        .bind(&ids)
        .fetch_one(&mut *tx)
        .await?;
        if eligible != i64::from(count) {
            return Err(ExposureError::Forbidden);
        }
        let (tag, row) = keys
            .issue(clock(&mut tx).await?, cards)
            .ok_or(ExposureError::Unavailable)?;
        let shard = i16::from(row.digest[0] % 16);
        sqlx::query(
            "INSERT INTO public.flow_engine_pages(digest,shard,key_id,nonce,manifest,cards,issued_ms,expires_ms)
             VALUES($1,$2,$3,$4,$5,$6,$7,$8)",
        )
        .bind(row.digest.as_slice()).bind(shard).bind(i64::from(row.key_id))
        .bind(row.nonce.as_slice()).bind(&row.manifest).bind(count)
        .bind(row.issued_ms).bind(row.expires_ms)
        .execute(&mut *tx).await?;
        let reserved = sqlx::query(
            "UPDATE public.flow_engine_capacity SET live_cards=live_cards+$2
             WHERE shard=$1 AND live_cards+$2<=6250",
        )
        .bind(shard)
        .bind(i64::from(count))
        .execute(&mut *tx)
        .await?;
        if reserved.rows_affected() != 1 {
            return Err(ExposureError::Capacity);
        }
        epoch_fence(&mut tx, Some(epoch), true).await?;
        tx.commit().await?;
        Ok(tag)
    }

    /// The caller resolves the current actor solely for live authority.
    /// No identity is persisted. An identical committed request is immutable.
    pub async fn append_organic(
        &self,
        keys: &Keyring,
        bytes: &[u8],
        actor: Option<i64>,
        epoch: i64,
    ) -> Result<EngineReceipt, ExposureError> {
        if bytes.len() > wire::MAX_FRAME_BYTES {
            return Err(ExposureError::Invalid);
        }
        let tag = bytes.get(4..36).ok_or(ExposureError::Invalid)?;
        let digest: Tag = Sha256::digest(tag).into();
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
            .authenticate(tag, &page.witness)
            .ok_or(ExposureError::Invalid)?;
        if cards.len() != page.cards || cards.iter().any(|card| card.editorial.is_some()) {
            return Err(ExposureError::Forbidden);
        }
        let count = u8::try_from(page.cards).map_err(|_| ExposureError::Invalid)?;
        let frame = wire::decode(bytes, count).ok_or(ExposureError::Invalid)?;
        let sequence = i16::try_from(frame.sequence).map_err(|_| ExposureError::Invalid)?;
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
        let now = clock(&mut tx).await?;
        if !(page.witness.issued_ms..page.witness.expires_ms).contains(&now) {
            return Err(ExposureError::Expired);
        }
        let ids: Vec<_> = cards.iter().map(|card| card.book_id).collect();
        let allowed = allowed(&mut tx, &ids, actor).await?;
        let mut accepted = frame.masks.map(|mask| mask & allowed);
        if now - page.witness.issued_ms < 1000 {
            accepted[1] = 0;
        }
        persist(&mut tx, &page, sequence, frame.request_digest, accepted).await?;
        epoch_fence(&mut tx, Some(epoch), true).await?;
        tx.commit().await?;
        Ok(EngineReceipt::Stored(accepted))
    }
}

async fn allowed(
    tx: &mut Transaction<'_, Postgres>,
    ids: &[i64],
    actor: Option<i64>,
) -> Result<u128, ExposureError> {
    let ordinals: Vec<i64> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
        "{ACTOR_DISCOVERY_CTE} SELECT x.ord FROM unnest($2::bigint[]) WITH ORDINALITY AS x(book_id,ord)
         JOIN rec_actor_books b ON b.id=x.book_id
         WHERE NOT EXISTS(SELECT 1 FROM rec_book_preferences p WHERE p.user_id=$1
           AND p.book_id=b.id AND p.hidden AND p.expires_at>now())"
    )))
    .bind(actor).bind(ids).fetch_all(&mut **tx).await?;
    let mut result = 0;
    for ordinal in ordinals {
        let i = usize::try_from(ordinal.checked_sub(1).ok_or(ExposureError::Unavailable)?)
            .map_err(|_| ExposureError::Unavailable)?;
        if i >= ids.len() {
            return Err(ExposureError::Unavailable);
        }
        result |= 1_u128 << i;
    }
    Ok(result)
}

async fn persist(
    tx: &mut Transaction<'_, Postgres>,
    page: &Page,
    sequence: i16,
    request: Tag,
    accepted: Masks,
) -> Result<(), ExposureError> {
    let digest = page.witness.digest;
    let ordinal = page.ordinal.checked_add(1).ok_or(ExposureError::Capacity)?;
    let reserved = sqlx::query(
        "UPDATE public.flow_engine_capacity SET pending_receipts=pending_receipts+1
         WHERE shard=$1 AND pending_receipts<4096",
    )
    .bind(page.shard)
    .execute(&mut **tx)
    .await?;
    if reserved.rows_affected() != 1 {
        return Err(ExposureError::Capacity);
    }
    let stamp = clock(tx).await?;
    if !(page.witness.issued_ms..page.witness.expires_ms).contains(&stamp) {
        return Err(ExposureError::Expired);
    }
    sqlx::query(
        "INSERT INTO public.flow_engine_receipts(page,sequence,ordinal,request_digest,accepted_ms,rendered,viewed,clicked)
         VALUES($1,$2,$3,$4,$5,$6,$7,$8)",
    )
    .bind(digest.as_slice()).bind(sequence).bind(ordinal).bind(request.as_slice()).bind(stamp)
    .bind(accepted[0].to_le_bytes().as_slice()).bind(accepted[1].to_le_bytes().as_slice())
    .bind(accepted[2].to_le_bytes().as_slice()).execute(&mut **tx).await?;
    sqlx::query(
        "UPDATE public.flow_engine_pages SET last_ordinal=$2,pending_count=pending_count+1 WHERE digest=$1",
    )
    .bind(digest.as_slice()).bind(ordinal).execute(&mut **tx).await?;
    Ok(())
}
