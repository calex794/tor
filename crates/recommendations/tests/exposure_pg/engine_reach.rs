//! Synthetic account disposition on actual accepted PostgreSQL FLOW receipts.
//! This is an adapter witness, not runtime identity persistence or collection.
#[path = "engine_reach/transaction.rs"]
mod transaction;
use sqlx::PgPool;
use tor_contracts::exposure::CardObservation;
use tor_recommendations::domain::flow_engine::{
    audience::{project_account_reach, AccountReachKey, ReachScope},
    witness::Tag,
};
pub(super) use transaction::Trial;

pub(super) async fn check_admitted_receipts(pool: &PgPool, page: Tag, cards: &[CardObservation]) {
    let issued: i64 = sqlx::query_scalar("SELECT issued_ms FROM flow_engine_pages WHERE digest=$1")
        .bind(page.as_slice())
        .fetch_one(pool)
        .await
        .unwrap();
    let rows: Vec<(Vec<u8>, Vec<u8>, Vec<u8>)> = sqlx::query_as(
        "SELECT rendered,viewed,clicked FROM flow_engine_receipts
         WHERE page=$1 AND NOT applied ORDER BY ordinal",
    )
    .bind(page.as_slice())
    .fetch_all(pool)
    .await
    .unwrap();
    assert_eq!(rows.len(), 2);
    let key = AccountReachKey::new(1, [7; 32]).unwrap();
    let binding = key.bind(page, Some(17)).unwrap();
    let receipts: Vec<_> = rows
        .into_iter()
        .enumerate()
        .map(|(index, (rendered, viewed, clicked))| {
            let masks =
                [rendered, viewed, clicked].map(|v| u128::from_le_bytes(v.try_into().unwrap()));
            let actor = if index == 0 { 18 } else { 17 };
            (masks, key.admit(page, &binding, Some(actor)))
        })
        .collect();
    let result = project_account_reach(page, issued, cards, [0; 3], true, &receipts).unwrap();
    assert_eq!(
        result.exact.masks,
        [1 | (1 << 7) | (1 << 64), 1 << 64, 1 << 7]
    );
    assert_eq!(result.scopes.len(), 2);
    assert_eq!(result.scopes[&ReachScope::Site].covered_views, 1);
    assert_eq!(
        result.scopes[&ReachScope::Book(cards[64].book_id)].covered_views,
        1
    );
    let replay =
        project_account_reach(page, issued, cards, result.exact.masks, false, &receipts).unwrap();
    assert!(replay.scopes.is_empty());
    println!("FLOW_HLL_BINDING_PROJECTION_OK accepted_receipts=2 synthetic=true replay=true");
}
