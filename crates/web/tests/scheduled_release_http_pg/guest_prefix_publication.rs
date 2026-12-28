//! Exact publication hooks: no guest-prefix work for private or open editions.
use super::{
    guest_prefix_outbox::{fixture, publish},
    pg,
};
use tor_books::{
    repositories::{
        guest_prefix::PgGuestPrefix,
        postgres::{DueReleaseOutcome, PgAuthoring},
    },
    services::authoring::{save_chapter, SaveChapterRequest},
};

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn auth_read_scheduled_publication_queues_only_after_release() {
    let (url, catalog, owner, book) = fixture().await;
    let pool = catalog.pool();
    let author = PgAuthoring::new(pool.clone());
    let prefix = PgGuestPrefix::new(pool);
    let source = "Visible beginning. The private tail belongs only to the full chapter.";
    let count = |chapter: i64| {
        pg(
            &url,
            &format!(
                "SELECT count(*) FROM outbox_events
                 WHERE event_type='GuestPrefixPrepare' AND aggregate_id={chapter}"
            ),
        )
    };

    // An ordinary open book with no prepared policy does not generate work.
    pg(
        &url,
        &format!("UPDATE books SET guest_policy_revision=0 WHERE id={book}"),
    );
    let ordinary = publish(&author, owner, book, 1, 'a', source).await;
    assert_eq!(count(ordinary.chapter_id), "0");
    pg(
        &url,
        &format!(
            "UPDATE books SET guest_policy_revision=1,guest_open_through_chapter_no=2
             WHERE id={book}"
        ),
    );
    let open = publish(&author, owner, book, 2, 'b', source).await;
    assert_eq!(count(open.chapter_id), "0");

    let pending = save_chapter(SaveChapterRequest {
        book_id: book as u64,
        chapter_id: None,
        number: 3,
        expected_revision: 0,
        title: "Scheduled guest prefix",
        body: source,
        access: "free",
        price_amount: 0,
        command_key: &"c".repeat(43),
    })
    .unwrap();
    let saved = author
        .create_pending_free_chapter(owner, &pending)
        .await
        .unwrap();
    assert_eq!(count(saved.chapter_id), "0");
    let utc = pg(
        &url,
        "SELECT to_char((now()+interval '1 hour') AT TIME ZONE 'UTC',
                'YYYY-MM-DD\"T\"HH24:MI')",
    );
    author
        .schedule_pending_free_chapter(
            owner,
            book,
            saved.chapter_id,
            saved.revision,
            saved.version_id,
            &utc,
        )
        .await
        .unwrap();
    assert_eq!(count(saved.chapter_id), "0");
    pg(
        &url,
        &format!(
            "UPDATE chapter_scheduled_releases SET scheduled_at=now()-interval '1 second'
             WHERE chapter_id={}",
            saved.chapter_id
        ),
    );
    assert_eq!(
        author.process_one_due_scheduled_release().await.unwrap(),
        Some((saved.chapter_id, DueReleaseOutcome::Published))
    );
    assert_eq!(count(saved.chapter_id), "1");
    assert_eq!(
        pg(
            &url,
            &format!(
                "SELECT count(*) FROM outbox_events
                 WHERE event_type='GuestPrefixPrepare' AND aggregate_id={}
                   AND payload->>'version_id'='{}'
                   AND payload->>'policy_revision'='1'",
                saved.chapter_id, saved.version_id
            ),
        ),
        "1"
    );
    assert_eq!(
        prefix
            .enqueue_missing_page(book, 1, 0, 64)
            .await
            .unwrap()
            .enqueued,
        0
    );
    author
        .release_pending_free_chapter(
            owner,
            book,
            saved.chapter_id,
            saved.revision,
            saved.version_id,
        )
        .await
        .unwrap();
    assert_eq!(count(saved.chapter_id), "1");
    pg(
        &url,
        &format!(
            "UPDATE outbox_events SET dead_at=clock_timestamp()
             WHERE event_type='GuestPrefixPrepare' AND aggregate_id={}",
            saved.chapter_id
        ),
    );
}
