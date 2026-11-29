//! Verify existing open reads and hard denials with the rollout fence closed.
use super::{
    guest_prefix_outbox::{fixture, publish},
    pg,
};
use tor_books::repositories::{
    guest_prefix::{GuestPrefixPreparation, GuestPrefixTarget, PgGuestPrefix},
    postgres::PgAuthoring,
};
use tor_reading::repositories::PgReader;

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn auth_read_pg_text_gate_preserves_open_read_and_never_uses_prefix_as_full() {
    let (url, catalog, owner, book) = fixture().await;
    let pool = catalog.pool();
    let author = PgAuthoring::new(pool.clone());
    let prefix = PgGuestPrefix::new(pool.clone());
    let reader = PgReader::new(pool);
    let source = format!("Visible beginning. {} PRIVATE_TAIL", "слово ".repeat(100));
    let saved = publish(&author, owner, book, 11, 'a', &source).await;
    assert_eq!(
        prefix
            .prepare_current(
                GuestPrefixTarget {
                    book_id: book,
                    chapter_id: saved.chapter_id,
                    version_id: saved.version_id,
                    policy_revision: 1,
                },
                &source,
            )
            .await,
        Ok(GuestPrefixPreparation::Stored)
    );
    let id = saved.chapter_id as u64;
    let (full, requires_same_origin) = reader
        .public_chapter_with_transport_for_session(id, None)
        .await
        .unwrap()
        .unwrap();
    assert!(!requires_same_origin);
    assert_eq!(full.version_id, saved.version_id as u64);
    assert_eq!(full.body_markdown, source);
    assert!(full.body_markdown.contains("PRIVATE_TAIL"));
    assert_eq!(reader.guest_chapter_excerpt(id, None).await.unwrap(), None);

    // Existing direct FREE reads survive unlisting. A separate site hold
    // revokes them; policy preparation must not silently change that contract.
    pg(
        &url,
        &format!("UPDATE books SET lifecycle_status='pending_deletion' WHERE id={book}"),
    );
    let unlisted = reader
        .public_chapter_for_session(id, None)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(unlisted.body_markdown, source);
    assert_eq!(reader.guest_chapter_excerpt(id, None).await.unwrap(), None);

    // A held chapter is neither a guest excerpt nor a full-body read.
    pg(
        &url,
        &format!(
            "UPDATE chapters SET admin_hold=TRUE WHERE id={};
             UPDATE outbox_events SET dead_at=clock_timestamp()
             WHERE event_type='GuestPrefixPrepare' AND aggregate_id={}
               AND delivered_at IS NULL AND dead_at IS NULL",
            saved.chapter_id, saved.chapter_id
        ),
    );
    assert_eq!(
        reader.public_chapter_for_session(id, None).await.unwrap(),
        None
    );
    assert_eq!(reader.guest_chapter_excerpt(id, None).await.unwrap(), None);
    assert_eq!(reader.guest_chapter_excerpt(0, None).await.unwrap(), None);
}
