//! Batch editorial authority for trusted page occurrences.
use super::*;

#[derive(Default)]
pub(super) struct Placements {
    ordinals: Vec<i64>,
    campaigns: Vec<i64>,
    revisions: Vec<i64>,
    books: Vec<i64>,
    slots: Vec<&'static str>,
}

impl Placements {
    pub(super) fn collect(cards: &[CardObservation]) -> Result<Self, ExposureError> {
        let mut batch = Self::default();
        for (index, card) in cards.iter().enumerate() {
            if let Some(placement) = card.editorial {
                batch
                    .ordinals
                    .push(i64::try_from(index).map_err(|_| ExposureError::Invalid)?);
                batch.campaigns.push(placement.campaign_id);
                batch.revisions.push(placement.revision);
                batch.books.push(card.book_id);
                batch.slots.push(placement.slot.as_str());
            }
        }
        Ok(batch)
    }

    pub(super) async fn lock(
        &self,
        tx: &mut Transaction<'_, Postgres>,
    ) -> Result<(), ExposureError> {
        if self.campaigns.is_empty() {
            return Ok(());
        }
        // Acquire locks in one order even when page occurrences are reversed.
        // SHARE conflicts with campaign pause/revision updates until we commit.
        sqlx::query(
            "SELECT id FROM public.editorial_campaigns
             WHERE id=ANY($1::bigint[]) ORDER BY id FOR SHARE",
        )
        .bind(&self.campaigns)
        .fetch_all(&mut **tx)
        .await?;
        Ok(())
    }

    pub(super) async fn denied(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        stamp: i64,
    ) -> Result<u128, ExposureError> {
        if self.campaigns.is_empty() {
            return Ok(0);
        }
        // Keep both probes correlated and bounded by the submitted campaign
        // and book keys. A flattened anti-join can scan the whole catalogue
        // for even a tiny placement batch. The live view remains authoritative.
        let denied: Vec<i64> = sqlx::query_scalar(
            "SELECT x.ordinal FROM unnest($1::bigint[],$2::bigint[],$3::bigint[],
               $4::bigint[],$5::text[]) x(ordinal,campaign_id,revision,book_id,slot)
             WHERE (
               SELECT true FROM public.editorial_campaigns c
               WHERE (c.id,c.revision,c.book_id,c.slot)=(x.campaign_id,x.revision,x.book_id,x.slot)
               AND c.status='active'
               AND c.starts_at<=to_timestamp($6::bigint::double precision/1000)
               AND c.ends_at>to_timestamp($6::bigint::double precision/1000)
               AND (SELECT true FROM public.rec_materializable_books b
                    WHERE b.id=c.book_id LIMIT 1) IS TRUE
               LIMIT 1
             ) IS NOT TRUE",
        )
        .bind(&self.ordinals)
        .bind(&self.campaigns)
        .bind(&self.revisions)
        .bind(&self.books)
        .bind(&self.slots)
        .bind(stamp)
        .fetch_all(&mut **tx)
        .await?;
        let mut mask = 0_u128;
        for ordinal in denied {
            let bit = u32::try_from(ordinal).map_err(|_| ExposureError::Unavailable)?;
            mask |= 1_u128.checked_shl(bit).ok_or(ExposureError::Unavailable)?;
        }
        Ok(mask)
    }
}
