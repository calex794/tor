use super::*;
use crate::repositories::feedback::discovery::ACTOR_DISCOVERY_CTE;
use sha2::{Digest, Sha256};

impl PgFlowEngine {
    /// Organic-only entry point. A tag is released after COMMIT.
    pub async fn register_organic(
        &self,
        keys: &Keyring,
        cards: &[CardObservation],
        epoch: i64,
    ) -> Result<Tag, ExposureError> {
        self.register(keys, cards, epoch, false, None, (None, None))
            .await
    }

    /// Register trusted render occurrences, including current editorial placements.
    pub async fn register_mixed(
        &self,
        keys: &Keyring,
        cards: &[CardObservation],
        epoch: i64,
    ) -> Result<Tag, ExposureError> {
        self.register(keys, cards, epoch, true, None, (None, None))
            .await
    }

    /// Shadow-only ephemeral correlation to the trusted renderer's legacy proofs.
    pub async fn register_linked(
        &self,
        keys: &Keyring,
        cards: &[CardObservation],
        epoch: i64,
        mixed: bool,
        legacy: &[Tag],
    ) -> Result<Tag, ExposureError> {
        self.register_linked_probed(keys, cards, epoch, mixed, legacy, None)
            .await
    }

    /// Register the standalone compact witness without legacy correlation rows.
    pub async fn register_unlinked_probed(
        &self,
        keys: &Keyring,
        cards: &[CardObservation],
        epoch: i64,
        mixed: bool,
        probe: Option<&RegistrationProbe>,
    ) -> Result<Tag, ExposureError> {
        self.register(keys, cards, epoch, mixed, None, (probe, None))
            .await
    }

    pub async fn register_linked_probed(
        &self,
        keys: &Keyring,
        cards: &[CardObservation],
        epoch: i64,
        mixed: bool,
        legacy: &[Tag],
        probe: Option<&RegistrationProbe>,
    ) -> Result<Tag, ExposureError> {
        if cards.len() != legacy.len() {
            return Err(ExposureError::Invalid);
        }
        self.register(keys, cards, epoch, mixed, Some(legacy), (probe, None))
            .await
    }

    /// Only the web composition root supplies a live, server-resolved actor.
    pub async fn register_account_page(
        &self,
        keys: &Keyring,
        cards: &[CardObservation],
        epoch: i64,
        mixed: bool,
        probe: Option<&RegistrationProbe>,
        actor: i64,
    ) -> Result<Tag, ExposureError> {
        self.register(keys, cards, epoch, mixed, None, (probe, Some(actor)))
            .await
    }

    async fn register(
        &self,
        keys: &Keyring,
        cards: &[CardObservation],
        epoch: i64,
        mixed: bool,
        legacy: Option<&[Tag]>,
        context: (Option<&RegistrationProbe>, Option<i64>),
    ) -> Result<Tag, ExposureError> {
        let (probe, actor) = context;
        if cards.is_empty()
            || cards.len() > manifest::MAX_CARDS
            || cards
                .iter()
                .any(|card| !card.valid() || (!mixed && card.editorial.is_some()))
        {
            return Err(ExposureError::Invalid);
        }
        let count = i16::try_from(cards.len()).map_err(|_| ExposureError::Invalid)?;
        RegistrationProbe::mark(probe, 1);
        let mut connection = self.pool.acquire().await?;
        RegistrationProbe::mark(probe, 11);
        let mut tx = sqlx::Connection::begin(&mut *connection).await?;
        RegistrationProbe::mark(probe, 2);
        Self::configure_transaction(&mut tx).await?;
        RegistrationProbe::mark(probe, 3);
        epoch_fence(&mut tx, Some(epoch), false).await?;
        RegistrationProbe::mark(probe, 4);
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
        RegistrationProbe::mark(probe, 5);
        let editorial = super::editorial::Placements::collect(cards)?;
        editorial.lock(&mut tx).await?;
        let issued = clock(&mut tx).await?;
        if editorial.denied(&mut tx, issued).await? != 0 {
            return Err(ExposureError::Forbidden);
        }
        let (tag, row) = keys
            .issue(issued, cards)
            .ok_or(ExposureError::Unavailable)?;
        let shard = i16::from(row.digest[0] % 16);
        let binding = self.reach_key().and_then(|key| key.bind(row.digest, actor));
        RegistrationProbe::mark(probe, 6);
        sqlx::query(
            "INSERT INTO public.flow_engine_pages(digest,shard,key_id,nonce,manifest,cards,issued_ms,expires_ms,reach_binding)
             VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9)",
        )
        .bind(row.digest.as_slice()).bind(shard).bind(i64::from(row.key_id))
        .bind(row.nonce.as_slice()).bind(&row.manifest).bind(count)
        .bind(row.issued_ms).bind(row.expires_ms)
        .bind(binding.as_ref().map(|value| value.tag()))
        .execute(&mut *tx).await?;
        RegistrationProbe::mark(probe, 7);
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
        RegistrationProbe::mark(probe, 8);
        if let Some(legacy) = legacy {
            cohort::link(&mut tx, row.digest, cards, legacy).await?;
        }
        RegistrationProbe::mark(probe, 9);
        epoch_fence(&mut tx, Some(epoch), true).await?;
        RegistrationProbe::mark(probe, 10);
        tx.commit().await?;
        Ok(tag)
    }

    /// An identical committed request keeps its original disposition.
    pub async fn append_organic(
        &self,
        keys: &Keyring,
        bytes: &[u8],
        actor: Option<i64>,
        epoch: i64,
    ) -> Result<EngineReceipt, ExposureError> {
        self.append(keys, bytes, actor, epoch, false, false).await
    }

    /// Append to a mixed page without changing an already committed receipt.
    pub async fn append_mixed(
        &self,
        keys: &Keyring,
        bytes: &[u8],
        actor: Option<i64>,
        epoch: i64,
    ) -> Result<EngineReceipt, ExposureError> {
        self.append(keys, bytes, actor, epoch, true, true).await
    }

    /// Apply the live web editorial switch to new admissions, not immutable replays.
    pub async fn append_shadow(
        &self,
        keys: &Keyring,
        bytes: &[u8],
        actor: Option<i64>,
        epoch: i64,
        editorial_enabled: bool,
    ) -> Result<EngineReceipt, ExposureError> {
        self.append(keys, bytes, actor, epoch, true, editorial_enabled)
            .await
    }

    async fn append(
        &self,
        keys: &Keyring,
        bytes: &[u8],
        actor: Option<i64>,
        epoch: i64,
        mixed: bool,
        editorial_enabled: bool,
    ) -> Result<EngineReceipt, ExposureError> {
        if bytes.len() > wire::MAX_FRAME_BYTES {
            return Err(ExposureError::Invalid);
        }
        let tag = bytes.get(4..36).ok_or(ExposureError::Invalid)?;
        let digest: Tag = Sha256::digest(tag).into();
        let mut tx = self.transaction().await?;
        epoch_fence(&mut tx, Some(epoch), false).await?;
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {PAGE_COLUMNS},reach_binding FROM public.flow_engine_pages WHERE digest=$1 FOR UPDATE"
        )))
        .bind(digest.as_slice())
        .fetch_optional(&mut *tx)
        .await
        .map_err(super::super::prewrite_lock_error)?
        .ok_or(ExposureError::Missing)?;
        let page = Page::read(&row)?;
        let cards = keys
            .authenticate(tag, &page.witness)
            .ok_or(ExposureError::Invalid)?;
        if cards.len() != page.cards
            || (!mixed && cards.iter().any(|card| card.editorial.is_some()))
        {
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
        let editorial = super::editorial::Placements::collect(&cards)?;
        if editorial_enabled {
            editorial.lock(&mut tx).await?;
        }
        let stamp = reserve_receipt(&mut tx, &page).await?;
        let ids: Vec<_> = cards.iter().map(|card| card.book_id).collect();
        let denied = if editorial_enabled {
            editorial.denied(&mut tx, stamp).await?
        } else {
            cards.iter().enumerate().fold(0_u128, |mask, (i, card)| {
                if card.editorial.is_some() {
                    mask | (1_u128 << i)
                } else {
                    mask
                }
            })
        };
        let allowed = allowed(&mut tx, &ids, actor).await? & !denied;
        let mut accepted = frame.masks.map(|mask| mask & allowed);
        accepted[1] &= frame
            .views_within_age(bytes, count, stamp - page.witness.issued_ms)
            .ok_or(ExposureError::Invalid)?;
        // A replay returned before this point. Only an accepted view on a
        // bound page can carry one register. The exact mask is independent.
        let mut claim = None;
        if accepted[1] != 0
            && let Some(key) = self.reach_key()
            && let Some(binding) = row.try_get::<Option<Vec<u8>>, _>("reach_binding")?
        {
            claim = key.contribution(digest, &binding, actor);
        }
        let receipt = Accepted {
            claim,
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

async fn reserve_receipt(
    tx: &mut Transaction<'_, Postgres>,
    page: &Page,
) -> Result<i64, ExposureError> {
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
    Ok(stamp)
}

struct Accepted {
    claim: Option<Vec<u8>>,
    sequence: i16,
    request: Tag,
    masks: Masks,
    stamp: i64,
}

async fn persist(
    tx: &mut Transaction<'_, Postgres>,
    page: &Page,
    receipt: &Accepted,
) -> Result<(), ExposureError> {
    let digest = page.witness.digest;
    let ordinal = page.ordinal.checked_add(1).ok_or(ExposureError::Capacity)?;
    let accepted = receipt.masks;
    sqlx::query(
        "INSERT INTO public.flow_engine_receipts(page,sequence,ordinal,request_digest,accepted_ms,rendered,viewed,clicked,reach_claim)
         VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9)",
    )
    .bind(digest.as_slice()).bind(receipt.sequence).bind(ordinal).bind(receipt.request.as_slice()).bind(receipt.stamp)
    .bind(accepted[0].to_le_bytes().as_slice()).bind(accepted[1].to_le_bytes().as_slice())
    .bind(accepted[2].to_le_bytes().as_slice()).bind(receipt.claim.as_deref()).execute(&mut **tx).await?;
    sqlx::query(
        "UPDATE public.flow_engine_pages SET last_ordinal=$2,pending_count=pending_count+1 WHERE digest=$1",
    )
    .bind(digest.as_slice()).bind(ordinal).execute(&mut **tx).await?;
    Ok(())
}
