//! Aggregate only bounded, trusted manifest occurrences, never individual readers.
use super::*;
use std::collections::BTreeMap;

type Key = (i64, &'static str, i64, &'static str);

fn key(card: &CardObservation) -> Key {
    (
        card.book_id,
        card.surface.as_str(),
        card.editorial.map_or(0, |p| p.campaign_id),
        card.editorial.map_or("", |p| p.slot.as_str()),
    )
}

fn group(
    cards: &[CardObservation],
    deltas: &[Counts],
) -> Result<BTreeMap<Key, Counts>, ExposureError> {
    if cards.len() != deltas.len() {
        return Err(ExposureError::Unavailable);
    }
    let mut groups = BTreeMap::<Key, Counts>::new();
    for (card, delta) in cards.iter().zip(deltas) {
        let row = groups.entry(key(card)).or_default();
        row.opportunities += delta.opportunities;
        row.rendered += delta.rendered;
        row.views += delta.views;
        row.clicks += delta.clicks;
        row.expired_unobserved += delta.expired_unobserved;
        row.replayed += delta.replayed;
    }
    Ok(groups)
}

#[derive(Default)]
struct Columns {
    books: Vec<i64>,
    surfaces: Vec<&'static str>,
    campaigns: Vec<i64>,
    slots: Vec<&'static str>,
    opportunities: Vec<i64>,
    rendered: Vec<i64>,
    views: Vec<i64>,
    clicks: Vec<i64>,
    expired: Vec<i64>,
    duplicates: Vec<i64>,
}
impl Columns {
    fn push(&mut self, (book, surface, campaign, slot): Key, row: Counts) {
        self.books.push(book);
        self.surfaces.push(surface);
        self.campaigns.push(campaign);
        self.slots.push(slot);
        self.opportunities.push(row.opportunities);
        self.rendered.push(row.rendered);
        self.views.push(row.views);
        self.clicks.push(row.clicks);
        self.expired.push(row.expired_unobserved);
        self.duplicates.push(row.replayed);
    }
}

pub(super) async fn apply(
    tx: &mut Transaction<'_, Postgres>,
    issued_ms: i64,
    cards: &[CardObservation],
    deltas: &[Counts],
) -> Result<(), ExposureError> {
    let bucket = issued_ms - issued_ms % 3_600_000;
    let mut registration = Columns::default();
    let mut events = Columns::default();
    for (key, row) in group(cards, deltas)? {
        if row.opportunities > 0 {
            registration.push(key, row);
        }
        if row.rendered | row.views | row.clicks | row.expired_unobserved | row.replayed != 0 {
            events.push(key, row);
        }
    }
    register(tx, bucket, &registration).await?;
    advance(tx, bucket, &events).await
}

async fn register(
    tx: &mut Transaction<'_, Postgres>,
    bucket: i64,
    rows: &Columns,
) -> Result<(), ExposureError> {
    if rows.books.is_empty() {
        return Ok(());
    }
    let result = sqlx::query(
        "INSERT INTO public.flow_engine_hourly(bucket_ms,book_id,surface,campaign_id,slot,opportunities)
         SELECT $1,x.* FROM unnest($2::bigint[],$3::text[],$4::bigint[],$5::text[],$6::bigint[])
           x(book_id,surface,campaign_id,slot,opportunities)
         ORDER BY book_id,surface,campaign_id,slot
         ON CONFLICT(bucket_ms,book_id,surface,campaign_id,slot) DO UPDATE
         SET opportunities=flow_engine_hourly.opportunities+EXCLUDED.opportunities",
    )
    .bind(bucket)
    .bind(&rows.books)
    .bind(&rows.surfaces)
    .bind(&rows.campaigns)
    .bind(&rows.slots)
    .bind(&rows.opportunities)
    .execute(&mut **tx)
    .await?;
    if result.rows_affected()
        != u64::try_from(rows.books.len()).map_err(|_| ExposureError::Unavailable)?
    {
        return Err(ExposureError::Unavailable);
    }
    Ok(())
}

async fn advance(
    tx: &mut Transaction<'_, Postgres>,
    bucket: i64,
    rows: &Columns,
) -> Result<(), ExposureError> {
    if rows.books.is_empty() {
        return Ok(());
    }
    // One grouped SQL mutation, with explicit ordered locks to limit deadlocks.
    // A missing aggregate fails the entire projection instead of losing evidence.
    let updated: i64 = sqlx::query_scalar(
        "WITH incoming AS MATERIALIZED (
           SELECT * FROM unnest($2::bigint[],$3::text[],$4::bigint[],$5::text[],
             $6::bigint[],$7::bigint[],$8::bigint[],$9::bigint[],$10::bigint[])
             x(book_id,surface,campaign_id,slot,r,v,c,e,d)
         ), locked AS MATERIALIZED (
           SELECT h.book_id,h.surface,h.campaign_id,h.slot
           FROM public.flow_engine_hourly h JOIN incoming x
             ON (h.book_id,h.surface,h.campaign_id,h.slot)=(x.book_id,x.surface,x.campaign_id,x.slot)
           WHERE h.bucket_ms=$1 ORDER BY h.book_id,h.surface,h.campaign_id,h.slot FOR UPDATE OF h
         ), updated AS (
           UPDATE public.flow_engine_hourly h SET rendered=h.rendered+x.r,views=h.views+x.v,
             clicks=h.clicks+x.c,expired_unobserved=h.expired_unobserved+x.e,duplicate_bits=h.duplicate_bits+x.d
           FROM incoming x JOIN locked l USING(book_id,surface,campaign_id,slot)
           WHERE h.bucket_ms=$1 AND (h.book_id,h.surface,h.campaign_id,h.slot)=
             (x.book_id,x.surface,x.campaign_id,x.slot) RETURNING 1
         ) SELECT count(*) FROM updated",
    )
    .bind(bucket)
    .bind(&rows.books)
    .bind(&rows.surfaces)
    .bind(&rows.campaigns)
    .bind(&rows.slots)
    .bind(&rows.rendered)
    .bind(&rows.views)
    .bind(&rows.clicks)
    .bind(&rows.expired)
    .bind(&rows.duplicates)
    .fetch_one(&mut **tx)
    .await?;
    if updated != i64::try_from(rows.books.len()).map_err(|_| ExposureError::Unavailable)? {
        return Err(ExposureError::Unavailable);
    }
    Ok(())
}

/// Reap a complete page once. The intersection is over the SAME ordinal,
/// not two independent totals. One sorted lock pass also advances expiry.
pub(super) async fn finalize(
    tx: &mut Transaction<'_, Postgres>,
    issued_ms: i64,
    cards: &[CardObservation],
    masks: Masks,
) -> Result<(), ExposureError> {
    let checked = projection::project(cards.len(), masks, false, &[])?;
    let mut groups = BTreeMap::<Key, [i64; 4]>::new();
    for (index, card) in cards.iter().enumerate() {
        let bit = 1_u128 << index;
        let viewed = checked.masks[1] & bit != 0;
        let clicked = checked.masks[2] & bit != 0;
        let row = groups.entry(key(card)).or_default();
        row[0] += 1;
        row[1] += i64::from(viewed);
        row[2] += i64::from(clicked);
        row[3] += i64::from(viewed && clicked);
    }
    let mut keys = Columns::default();
    let mut occurrences = Vec::with_capacity(groups.len());
    let mut viewed = Vec::with_capacity(groups.len());
    let mut clicked = Vec::with_capacity(groups.len());
    let mut both = Vec::with_capacity(groups.len());
    for (key, row) in groups {
        keys.push(key, Counts::default());
        occurrences.push(row[0]);
        viewed.push(row[1]);
        clicked.push(row[2]);
        both.push(row[3]);
    }
    let updated: i64 = sqlx::query_scalar(
        "WITH incoming AS MATERIALIZED (
           SELECT * FROM unnest($2::bigint[],$3::text[],$4::bigint[],$5::text[],
             $6::bigint[],$7::bigint[],$8::bigint[],$9::bigint[])
             x(book_id,surface,campaign_id,slot,n,v,c,b)
         ), locked AS MATERIALIZED (
           SELECT h.book_id,h.surface,h.campaign_id,h.slot
           FROM public.flow_engine_hourly h JOIN incoming x
             ON (h.book_id,h.surface,h.campaign_id,h.slot)=(x.book_id,x.surface,x.campaign_id,x.slot)
           WHERE h.bucket_ms=$1 ORDER BY h.book_id,h.surface,h.campaign_id,h.slot FOR UPDATE OF h
         ), updated AS (
           UPDATE public.flow_engine_hourly h SET
             expired_unobserved=h.expired_unobserved+(x.n-x.v),
             finalized_occurrences=h.finalized_occurrences+x.n,
             finalized_views=h.finalized_views+x.v,
             finalized_clicks=h.finalized_clicks+x.c,
             view_click_pairs=h.view_click_pairs+x.b
           FROM incoming x JOIN locked l USING(book_id,surface,campaign_id,slot)
           WHERE h.bucket_ms=$1 AND (h.book_id,h.surface,h.campaign_id,h.slot)=
             (x.book_id,x.surface,x.campaign_id,x.slot) RETURNING 1
         ) SELECT count(*) FROM updated",
    )
    .bind(issued_ms - issued_ms % 3_600_000)
    .bind(&keys.books)
    .bind(&keys.surfaces)
    .bind(&keys.campaigns)
    .bind(&keys.slots)
    .bind(&occurrences)
    .bind(&viewed)
    .bind(&clicked)
    .bind(&both)
    .fetch_one(&mut **tx)
    .await?;
    if updated != i64::try_from(keys.books.len()).map_err(|_| ExposureError::Unavailable)? {
        return Err(ExposureError::Unavailable);
    }
    Ok(())
}
