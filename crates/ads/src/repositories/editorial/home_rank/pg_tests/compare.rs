//! Exact SQL/M9b comparison, never allowing the SQL fallback in the oracle.
use super::super::super::home::cards_from_rows;
use super::*;
use crate::domain::editorial::HomeCard;
use crate::domain::home_pacing::{CampaignTarget, Evidence, PacingSnapshot};

pub(super) type CandidateRow = (
    i64,
    String,
    Option<i64>,
    Option<i64>,
    Option<i64>,
    Option<i16>,
    Option<i64>,
    bool,
    i64,
    i64,
);

fn candidate_rows(rows: &[PgRow]) -> Vec<CandidateRow> {
    let mut keys: Vec<CandidateRow> = rows
        .iter()
        .map(|r| {
            (
                r.get("book_id"),
                r.get("title"),
                r.get("owner_user_id"),
                r.get("campaign_id"),
                r.get("revision"),
                r.get("priority"),
                r.get("daily_view_target"),
                r.get("pacing_eligible"),
                r.get("bucket"),
                r.get("now_epoch"),
            )
        })
        .collect();
    keys.sort_unstable_by_key(|r| r.0);
    keys
}

type CardKey = (i64, String, Option<(i64, i64)>);

fn card_keys(cards: Vec<HomeCard>) -> Vec<CardKey> {
    cards
        .into_iter()
        .map(|c| match c {
            HomeCard::Organic { book_id, title } => (book_id, title, None),
            HomeCard::Editorial(c) => (c.book_id, c.title, Some((c.campaign_id, c.revision))),
        })
        .collect()
}

fn pacing_from_rows(rows: &[CandidateRow]) -> PacingSnapshot {
    let records = rows
        .iter()
        .filter_map(|row| {
            if !row.7 {
                return None;
            }
            let target = CampaignTarget {
                book_id: row.0,
                campaign_id: row.3?,
                revision: row.4?,
                daily_views: u64::try_from(row.6?).ok()?,
            };
            let evidence = Evidence {
                campaign_id: target.campaign_id,
                book_id: target.book_id,
                until_epoch: (row.9 - 900) / 3600 * 3600,
                checked_at_epoch: row.9,
                observed_views: Some(0),
            };
            Some((target, evidence))
        })
        .collect();
    PacingSnapshot::new(records).unwrap()
}

pub(super) async fn parity(
    fixture: &Fixture,
    generation: &Generation,
    viewer: Option<&Viewer>,
) -> Vec<CandidateRow> {
    let mut tx = fixture.pool.begin().await.unwrap();
    limits(&mut tx, true).await.unwrap();
    let expected = PgEditorial::sql_home_rows_in(&mut tx, viewer)
        .await
        .unwrap();
    let actual = read_generation(&mut tx, generation, viewer)
        .await
        .expect("M9b error must not be hidden by fallback")
        .expect("M9b must serve this exact generation");
    let keys = candidate_rows(&expected);
    assert_eq!(
        candidate_rows(&actual),
        keys,
        "full candidate/receipt parity"
    );
    let pacing = pacing_from_rows(&keys);
    assert_eq!(
        card_keys(cards_from_rows(actual, Some(&pacing)).unwrap()),
        card_keys(cards_from_rows(expected, Some(&pacing)).unwrap()),
        "exact ordered A4 output"
    );
    tx.commit().await.unwrap();
    keys
}

pub(super) async fn tiers(fixture: &Fixture, rows: &[CandidateRow]) -> Vec<String> {
    let ids: Vec<i64> = rows.iter().map(|row| row.0).collect();
    sqlx::query_scalar(
        "SELECT DISTINCT access_level::text FROM books
         WHERE id=ANY($1::bigint[]) ORDER BY access_level::text",
    )
    .bind(ids)
    .fetch_all(&fixture.pool)
    .await
    .unwrap()
}
