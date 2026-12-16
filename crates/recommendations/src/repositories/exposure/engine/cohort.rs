//! Optional short-lived pairing. Never infer people or certify unmatched traffic.
use super::*;

pub(super) async fn link(
    tx: &mut Transaction<'_, Postgres>,
    page: Tag,
    cards: &[CardObservation],
    legacy: &[Tag],
) -> Result<(), ExposureError> {
    let hashes: Vec<Vec<u8>> = legacy.iter().map(|hash| hash.to_vec()).collect();
    let books: Vec<_> = cards.iter().map(|card| card.book_id).collect();
    let surfaces: Vec<_> = cards.iter().map(|card| card.surface.as_str()).collect();
    let campaigns: Vec<_> = cards
        .iter()
        .map(|card| card.editorial.map_or(0, |ad| ad.campaign_id))
        .collect();
    let revisions: Vec<_> = cards
        .iter()
        .map(|card| card.editorial.map_or(0, |ad| ad.revision))
        .collect();
    let slots: Vec<_> = cards
        .iter()
        .map(|card| card.editorial.map_or("", |ad| ad.slot.as_str()))
        .collect();
    let inserted = sqlx::query(
        "INSERT INTO public.flow_engine_shadow_links(page,ordinal,legacy_digest,book_id,surface,
         campaign_id,campaign_revision,slot)
         SELECT $1,(x.ord-1)::smallint,x.digest,x.book_id,x.surface,x.campaign,x.revision,x.slot
         FROM unnest($2::bytea[],$3::bigint[],$4::text[],$5::bigint[],$6::bigint[],$7::text[])
         WITH ORDINALITY x(digest,book_id,surface,campaign,revision,slot,ord)",
    )
    .bind(page.as_slice())
    .bind(hashes)
    .bind(books)
    .bind(surfaces)
    .bind(campaigns)
    .bind(revisions)
    .bind(slots)
    .execute(&mut **tx)
    .await?;
    if inserted.rows_affected() != u64::try_from(cards.len()).map_err(|_| ExposureError::Invalid)? {
        return Err(ExposureError::Unavailable);
    }
    Ok(())
}

pub(super) async fn finish(
    tx: &mut Transaction<'_, Postgres>,
    page: &Page,
) -> Result<(), ExposureError> {
    let digest = page.witness.digest;
    let ordinals: Vec<i16> = sqlx::query_scalar(
        "SELECT ordinal FROM public.flow_engine_shadow_links WHERE page=$1 ORDER BY ordinal FOR UPDATE",
    )
    .bind(digest.as_slice())
    .fetch_all(&mut **tx)
    .await?;
    if ordinals.is_empty() {
        return Ok(());
    }
    if ordinals.len() != page.cards
        || ordinals
            .iter()
            .enumerate()
            .any(|(i, ordinal)| usize::try_from(*ordinal).ok() != Some(i))
    {
        return Err(ExposureError::Unavailable);
    }
    let bucket = page.witness.issued_ms - page.witness.issued_ms % 3_600_000;
    // The page and all links are locked. Legacy expiry cannot change the
    // observed final bits after this read. Missing and boundary cases are not
    // treated as zero views. Cascading link deletion is in this same commit.
    sqlx::query(
        "WITH bits AS (
           SELECT book_id,surface,campaign_id,slot,legacy_bucket_ms,legacy_mask,
             ((get_byte($3::bytea,ordinal/8)>>(ordinal%8))&1)
             +2*((get_byte($4::bytea,ordinal/8)>>(ordinal%8))&1)
             +4*((get_byte($5::bytea,ordinal/8)>>(ordinal%8))&1) AS compact_mask
           FROM public.flow_engine_shadow_links WHERE page=$1
         ), grouped AS (
           SELECT book_id,surface,campaign_id,slot,count(*) AS selected,
             count(*) FILTER(WHERE legacy_bucket_ms=$2) AS matched,
             count(*) FILTER(WHERE legacy_bucket_ms IS NULL) AS missing,
             count(*) FILTER(WHERE legacy_bucket_ms<>$2) AS boundary,
             count(*) FILTER(WHERE legacy_bucket_ms=$2 AND legacy_mask<>compact_mask) AS mismatched,
             count(*) FILTER(WHERE legacy_bucket_ms=$2 AND (legacy_mask&1)<>0) AS legacy_rendered,
             count(*) FILTER(WHERE legacy_bucket_ms=$2 AND (legacy_mask&2)<>0) AS legacy_views,
             count(*) FILTER(WHERE legacy_bucket_ms=$2 AND (legacy_mask&4)<>0) AS legacy_clicks,
             count(*) FILTER(WHERE legacy_bucket_ms=$2 AND (compact_mask&1)<>0) AS compact_rendered,
             count(*) FILTER(WHERE legacy_bucket_ms=$2 AND (compact_mask&2)<>0) AS compact_views,
             count(*) FILTER(WHERE legacy_bucket_ms=$2 AND (compact_mask&4)<>0) AS compact_clicks
           FROM bits GROUP BY 1,2,3,4
         )
         INSERT INTO public.flow_engine_shadow_hourly AS h(bucket_ms,book_id,surface,campaign_id,slot,
           selected,matched,missing,boundary,mismatched,legacy_rendered,legacy_views,legacy_clicks,
           compact_rendered,compact_views,compact_clicks)
         SELECT $2,g.* FROM grouped g ORDER BY book_id,surface,campaign_id,slot
         ON CONFLICT(bucket_ms,book_id,surface,campaign_id,slot) DO UPDATE SET
           selected=h.selected+EXCLUDED.selected,matched=h.matched+EXCLUDED.matched,
           missing=h.missing+EXCLUDED.missing,boundary=h.boundary+EXCLUDED.boundary,
           mismatched=h.mismatched+EXCLUDED.mismatched,
           legacy_rendered=h.legacy_rendered+EXCLUDED.legacy_rendered,
           legacy_views=h.legacy_views+EXCLUDED.legacy_views,
           legacy_clicks=h.legacy_clicks+EXCLUDED.legacy_clicks,
           compact_rendered=h.compact_rendered+EXCLUDED.compact_rendered,
           compact_views=h.compact_views+EXCLUDED.compact_views,
           compact_clicks=h.compact_clicks+EXCLUDED.compact_clicks",
    )
    .bind(digest.as_slice())
    .bind(bucket)
    .bind(page.masks[0].to_le_bytes().as_slice())
    .bind(page.masks[1].to_le_bytes().as_slice())
    .bind(page.masks[2].to_le_bytes().as_slice())
    .execute(&mut **tx)
    .await?;
    Ok(())
}
