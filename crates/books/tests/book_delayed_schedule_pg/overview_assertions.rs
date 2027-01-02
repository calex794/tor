//! Shared S058 projection parity checks on the disposable database.
use tor_books::repositories::postgres::PgAuthoring;

pub(super) async fn assert_owner_card_matches_queue(author: &PgAuthoring, owner: i64, book: i64) {
    let queue = author.book_queue_preview(owner, book).await.unwrap();
    let cards = author.owned_book_card_facts(owner, &[book]).await.unwrap();
    let card = cards.get(&book).expect("live owner card");
    assert_eq!(card.waiting, queue.waiting);
    assert_eq!(card.enabled, queue.schedule.enabled);
    assert_eq!(card.blocked, queue.blocked);
    assert_eq!(card.reserve_days, queue.reserve_days);
    assert_eq!(card.next_moscow, queue.next_moscow);
    assert_eq!(card.last_moscow, queue.last_moscow);
    let ranked = author.owner_queue_order_keys(owner, &[book]).await.unwrap();
    let expected =
        if card.enabled && !card.blocked && card.waiting == 0 && card.project_status != "completed"
        {
            Some(0)
        } else {
            card.reserve_days
        };
    assert_eq!(ranked.get(&book), Some(&expected));
}

pub(super) async fn assert_overview_queue(
    author: &PgAuthoring,
    owner: i64,
    stranger: i64,
    digest: &[u8; 32],
    expected_waiting: i64,
) {
    let summary = author
        .workspace_overview_queue(owner, digest)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(summary.waiting_enabled, expected_waiting);
    assert_eq!(summary.low_reserve, 0);
    assert_eq!(summary.moderation, 0);
    assert!(author
        .workspace_overview_queue(stranger, digest)
        .await
        .unwrap()
        .is_none());
}
