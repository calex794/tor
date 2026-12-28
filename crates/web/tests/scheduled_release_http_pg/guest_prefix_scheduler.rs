//! Real PostgreSQL acceptance for the bounded catalog cursor.
use super::{
    guest_prefix_outbox::{fixture, publish},
    pg,
};
use tor_books::{
    repositories::{
        guest_prefix::{
            GuestPrefixPreparation,
            GuestPrefixSweepCursor::{Books, Chapters},
            PgGuestPrefix, MAX_GUEST_PREFIX_BOOK_PAGE,
        },
        postgres::PgAuthoring,
    },
    services::authoring::AuthorError,
};
use tor_web::guest_prefix_worker::{GuestPrefixConsumer, GuestPrefixWorkerOutcome};

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn auth_read_sweep_step_rechecks_revision_and_advances_empty_book_page() {
    let (url, catalog, owner, book) = fixture().await;
    let pool = catalog.pool();
    let author = PgAuthoring::new(pool.clone());
    let prefix = PgGuestPrefix::new(pool.clone());
    let source = "Visible beginning. The private tail belongs only to the full chapter.";
    // Model an edition published before opt-in; the catalog must backfill it.
    pg(
        &url,
        &format!("UPDATE books SET guest_policy_revision=0 WHERE id={book}"),
    );
    publish(&author, owner, book, 7, 'a', source).await;
    pg(
        &url,
        &format!("UPDATE books SET guest_policy_revision=1 WHERE id={book}"),
    );
    let start = Books {
        after_book_id: book - 1,
    };
    assert_eq!(
        prefix.sweep_step(Books { after_book_id: -1 }).await,
        Err(AuthorError::Invalid)
    );
    let discovered = prefix.sweep_step(start).await.unwrap();
    let stale = Chapters {
        book_id: book,
        policy_revision: 1,
        after_chapter_no: 0,
    };
    assert_eq!(discovered.next, Some(stale));
    assert_eq!(discovered.enqueued, 0);
    pg(
        &url,
        &format!("UPDATE books SET guest_policy_revision=2 WHERE id={book}"),
    );
    let skipped = prefix.sweep_step(stale).await.unwrap();
    assert!(skipped.stale_book);
    assert_eq!(skipped.enqueued, 0);
    let after_book = Books {
        after_book_id: book,
    };
    assert_eq!(skipped.next, Some(after_book));

    let current = prefix.sweep_step(start).await.unwrap().next.unwrap();
    assert_eq!(
        current,
        Chapters {
            book_id: book,
            policy_revision: 2,
            after_chapter_no: 0,
        }
    );
    let first = prefix.sweep_step(current).await.unwrap();
    assert_eq!(first.enqueued, 1);
    assert_eq!(first.next, Some(after_book));
    assert_eq!(prefix.sweep_step(current).await.unwrap().enqueued, 0);

    // A later publication has already queued its job; the sweep deduplicates.
    publish(&author, owner, book, 8, 'b', source).await;
    assert_eq!(prefix.sweep_step(current).await.unwrap().enqueued, 0);
    assert_eq!(
        pg(
            &url,
            &format!(
                "SELECT count(*) FROM outbox_events
                 WHERE event_type='GuestPrefixPrepare' AND payload->>'book_id'='{book}'"
            ),
        ),
        "2"
    );
    // No consumer should inherit this test's unfinished events.
    pg(
        &url,
        &format!(
            "UPDATE outbox_events SET dead_at=clock_timestamp()
             WHERE event_type='GuestPrefixPrepare' AND payload->>'book_id'='{book}'"
        ),
    );

    // A full page of ordinary, unprepared books cannot cause a global
    // eligibility scan or an early end to the pass.
    let last: i64 = pg(
        &url,
        &format!(
            "WITH inserted AS (
                INSERT INTO books(source_identity,target_language,title,visibility,
                                  owner_user_id,access_level,guest_policy_revision)
                SELECT 'ci:auth-read-sweep:{book}:' || n::text,'ru','Unprepared book',
                       'public',{owner},'basic',0
                FROM generate_series(1,{MAX_GUEST_PREFIX_BOOK_PAGE}) AS n
                RETURNING id
             ) SELECT max(id) FROM inserted"
        ),
    )
    .parse()
    .unwrap();
    let empty = prefix.sweep_step(after_book).await.unwrap();
    assert_eq!(empty.enqueued, 0);
    assert!(!empty.stale_book);
    assert_eq!(
        empty.next,
        Some(Books {
            after_book_id: last,
        })
    );
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn auth_read_repair_preserves_terminal_events_and_limits_generations() {
    let (url, catalog, owner, book) = fixture().await;
    let pool = catalog.pool();
    let author = PgAuthoring::new(pool.clone());
    let prefix = PgGuestPrefix::new(pool.clone());
    let worker = GuestPrefixConsumer::new(&catalog);
    let source = "Visible beginning. The private tail belongs only to the full chapter.";

    let delivered = publish(&author, owner, book, 7, 'a', source).await;
    assert_eq!(
        prefix
            .enqueue_missing_page(book, 1, 0, 64)
            .await
            .unwrap()
            .enqueued,
        0
    );
    assert_eq!(
        worker.run_one_legacy().await.unwrap(),
        GuestPrefixWorkerOutcome::Prepared(GuestPrefixPreparation::Stored)
    );
    // Simulate loss of a rebuildable derivative, not loss of the source.
    pg(
        &url,
        &format!(
            "DELETE FROM chapter_version_guest_prefixes WHERE version_id={}",
            delivered.version_id
        ),
    );
    let dead = publish(&author, owner, book, 8, 'b', source).await;
    let invalid = publish(&author, owner, book, 9, 'c', source).await;
    assert_eq!(
        prefix
            .enqueue_missing_page(book, 1, 0, 64)
            .await
            .unwrap()
            .enqueued,
        0
    );
    // Inject exhausted and early permanent failures with no receipt.
    pg(
        &url,
        &format!(
            "UPDATE outbox_events SET attempts=12,dead_at=clock_timestamp()
             WHERE event_type='GuestPrefixPrepare' AND aggregate_id={};
             UPDATE outbox_events SET attempts=1,dead_at=clock_timestamp()-interval '2 hours'
             WHERE event_type='GuestPrefixPrepare' AND aggregate_id={}",
            dead.chapter_id, invalid.chapter_id
        ),
    );
    assert_eq!(
        prefix
            .enqueue_missing_page(book, 1, 0, 64)
            .await
            .unwrap()
            .enqueued,
        0,
        "cooldown and permanent-failure guard"
    );
    pg(
        &url,
        &format!(
            "UPDATE outbox_events SET delivered_at=clock_timestamp()-interval '2 hours'
             WHERE event_type='GuestPrefixPrepare' AND aggregate_id={};
             UPDATE outbox_events SET dead_at=clock_timestamp()-interval '2 hours'
             WHERE event_type='GuestPrefixPrepare' AND aggregate_id={}",
            delivered.chapter_id, dead.chapter_id
        ),
    );

    let (first, second) = tokio::join!(
        prefix.enqueue_missing_page(book, 1, 0, 64),
        prefix.enqueue_missing_page(book, 1, 0, 64)
    );
    assert_eq!(first.unwrap().enqueued + second.unwrap().enqueued, 2);
    assert_eq!(
        pg(
            &url,
            &format!(
                "SELECT count(*) FROM outbox_events
                 WHERE event_type='GuestPrefixPrepare' AND payload->>'book_id'='{book}'
                   AND dedupe_key LIKE '%:repair:1'"
            ),
        ),
        "2"
    );
    for _ in 0..2 {
        assert_eq!(
            worker.run_one_legacy().await.unwrap(),
            GuestPrefixWorkerOutcome::Prepared(GuestPrefixPreparation::Stored)
        );
    }
    assert_eq!(
        pg(
            &url,
            &format!(
                "SELECT count(*) FROM outbox_events e
                 JOIN event_deliveries d ON d.event_id=e.id
                 WHERE e.event_type='GuestPrefixPrepare' AND e.payload->>'book_id'='{book}'
                   AND d.consumer='guest_prefix_prepare_v1'"
            ),
        ),
        "3",
        "original and repair delivery receipts survive"
    );
    assert_eq!(
        pg(
            &url,
            &format!(
                "SELECT count(*) FROM outbox_events
                 WHERE event_type='GuestPrefixPrepare' AND aggregate_id={}
                   AND dead_at IS NOT NULL AND attempts=12
                   AND dedupe_key NOT LIKE '%:repair:1'",
                dead.chapter_id
            ),
        ),
        "1",
        "original exhausted event is not reset"
    );
    pg(
        &url,
        &format!(
            "DELETE FROM chapter_version_guest_prefixes WHERE version_id={};
             UPDATE outbox_events SET delivered_at=clock_timestamp()-interval '2 hours'
             WHERE event_type='GuestPrefixPrepare' AND aggregate_id={}
               AND delivered_at IS NOT NULL",
            dead.version_id, dead.chapter_id
        ),
    );
    assert_eq!(
        prefix
            .enqueue_missing_page(book, 1, 0, 64)
            .await
            .unwrap()
            .enqueued,
        0,
        "no unlimited repair generations"
    );
}
