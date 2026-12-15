//! Aggregate only bounded, trusted manifest occurrences, never individual readers.
use super::*;
use std::collections::BTreeMap;

type Key = (i64, &'static str, i64, &'static str);

fn group(cards: &[CardObservation], deltas: &[Counts]) -> Result<BTreeMap<Key, Counts>, ExposureError> {
    if cards.len() != deltas.len() {
        return Err(ExposureError::Unavailable);
    }
    let mut groups = BTreeMap::<Key, Counts>::new();
    for (card, delta) in cards.iter().zip(deltas) {
        let key = (
            card.book_id,
            card.surface.as_str(),
            card.editorial.map_or(0, |p| p.campaign_id),
            card.editorial.map_or("", |p| p.slot.as_str()),
        );
        let row = groups.entry(key).or_default();
        row.opportunities += delta.opportunities;
        row.rendered += delta.rendered;
        row.views += delta.views;
        row.clicks += delta.clicks;
        row.expired_unobserved += delta.expired_unobserved;
        row.replayed += delta.replayed;
    }
    Ok(groups)
}

pub(super) async fn apply(
    tx: &mut Transaction<'_, Postgres>,
    issued_ms: i64,
    cards: &[CardObservation],
    deltas: &[Counts],
) -> Result<(), ExposureError> {
    let bucket = issued_ms - issued_ms % 3_600_000;
    // Stable key order across pages. Registration and deltas use the same
    // transaction; a missing aggregate row must fail rather than lose evidence.
    for ((book, surface, campaign, slot), row) in group(cards, deltas)? {
        if row.opportunities > 0 {
            sqlx::query(
                "INSERT INTO public.flow_engine_hourly(bucket_ms,book_id,surface,campaign_id,slot,opportunities)
                 VALUES($1,$2,$3,$4,$5,$6)
                 ON CONFLICT(bucket_ms,book_id,surface,campaign_id,slot) DO UPDATE
                 SET opportunities=flow_engine_hourly.opportunities+EXCLUDED.opportunities",
            )
            .bind(bucket).bind(book).bind(surface).bind(campaign).bind(slot).bind(row.opportunities)
            .execute(&mut **tx).await?;
        }
        if row.rendered | row.views | row.clicks | row.expired_unobserved | row.replayed == 0 {
            continue;
        }
        let updated = sqlx::query(
            "UPDATE public.flow_engine_hourly SET rendered=rendered+$6,views=views+$7,
                clicks=clicks+$8,expired_unobserved=expired_unobserved+$9,duplicate_bits=duplicate_bits+$10
             WHERE bucket_ms=$1 AND book_id=$2 AND surface=$3 AND campaign_id=$4 AND slot=$5",
        )
        .bind(bucket).bind(book).bind(surface).bind(campaign).bind(slot)
        .bind(row.rendered).bind(row.views).bind(row.clicks).bind(row.expired_unobserved).bind(row.replayed)
        .execute(&mut **tx).await?;
        if updated.rows_affected() != 1 {
            return Err(ExposureError::Unavailable);
        }
    }
    Ok(())
}
