//! S058: B-06 chapter release and book schedule slot must commit together.
//! Every writing test runs only on disposable /tor_ci PostgreSQL.
mod slot_fixture {
    include!("authoring_pg/slot_fixture.rs");
}

use sqlx::{Connection, PgPool};
use tor_books::{
    repositories::postgres::{
        book_delayed_schedule::{BookSlotFrontier, BookSlotReleaseOutcome},
        PgAuthoring,
    },
    services::authoring::{new_book, save_chapter, AuthorError, SaveChapterRequest},
};

async fn disable_abandoned_due_slots(pool: &PgPool) {
    // Interrupted tests can leave an enabled, overdue schedule behind. The
    // production worker has a GLOBAL queue: a later test must not accidentally
    // claim that orphan and mistake it for its own newly created Book.
    // Never consume occurrences or touch other tests' or user schedules.
    let disabled: Vec<i64> = sqlx::query_scalar(
        r#"UPDATE book_delayed_publication_settings s
           SET enabled=FALSE,
               anchor_date=NULL,
               next_slot_at=NULL,
               next_slot_index=NULL,
               schedule_revision=s.schedule_revision+1,
               updated_at=clock_timestamp()
           FROM books b
           WHERE b.id=s.book_id AND s.enabled
             AND s.next_slot_at<=clock_timestamp()
             AND b.source_identity LIKE ANY (ARRAY[
                 'tor-ci:s058-release:%',
                 'tor-ci:s058-frontier:%',
                 'tor-ci:s058-occurrence:%',
                 'tor-ci:s058-queue-stress:%',
                 'ci:s058-paid:%',
                 'ci:s058-paid-block:%'
             ])
           RETURNING s.book_id"#,
    )
    .fetch_all(pool)
    .await
    .expect("clean disposable S058 test fixtures");
    if !disabled.is_empty() {
        eprintln!("S058 cleaned abandoned due test books: {disabled:?}");
    }
}

async fn fixture(pool: &PgPool, suffix: &str) -> (PgAuthoring, i64, i64) {
    let user: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash,can_create_books)
         VALUES($1,'Book slot owner','$argon2id$test',true)
         ON CONFLICT(email_normalized) DO UPDATE SET display_name=EXCLUDED.display_name,can_create_books=true
         RETURNING id",
    )
    .bind(format!("s058-release-{suffix}@tor-ci.example"))
    .fetch_one(pool)
    .await
    .unwrap();
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let book = new_book(
        &format!("tor-ci:s058-release:{user}:{suffix}:{nonce}"),
        "ru",
        &format!("S058 release {suffix} {nonce}"),
        &format!("{nonce:043x}"),
    )
    .unwrap();
    let author = PgAuthoring::new(pool.clone());
    let book_id = author.create_owned_book(user, &book).await.unwrap();
    let first = save_chapter(SaveChapterRequest {
        book_id: book_id as u64,
        chapter_id: None,
        number: 1,
        expected_revision: 0,
        title: "Уже доступная",
        body: "Первая глава",
        access: "free",
        price_amount: 0,
        command_key: &format!("{:043x}", ((book_id as u128) << 32) | 1),
    })
    .unwrap();
    author.create_free_chapter(user, &first).await.unwrap();
    slot_fixture::approve_book(pool, book_id).await;
    (author, user, book_id)
}

async fn pending(author: &PgAuthoring, owner: i64, book: i64, number: i32) -> (i64, i64) {
    let key = format!("{:043x}", ((book as u128) << 32) | (number as u128));
    let request = save_chapter(SaveChapterRequest {
        book_id: book as u64,
        chapter_id: None,
        number,
        expected_revision: 0,
        title: "Приватная бесплатная",
        body: "Текст закрытой главы",
        access: "free",
        price_amount: 0,
        command_key: &key,
    })
    .unwrap();
    let saved = author
        .create_pending_free_chapter(owner, &request)
        .await
        .unwrap();
    (saved.chapter_id, saved.version_id)
}

async fn due(pool: &PgPool, book: i64) {
    sqlx::query(
        "UPDATE book_delayed_publication_settings
         SET next_slot_at=clock_timestamp()-interval '1 second' WHERE book_id=$1",
    )
    .bind(book)
    .execute(pool)
    .await
    .unwrap();
}

async fn slot_test_pool() -> (PgPool, sqlx::PgConnection) {
    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL");
    assert!(url.ends_with("/tor_ci"), "Never touch production");
    let mut lock = sqlx::PgConnection::connect(&url).await.unwrap();
    sqlx::query("SELECT pg_advisory_lock(580058)")
        .execute(&mut lock)
        .await
        .unwrap();
    let pool = PgPool::connect(&url).await.unwrap();
    disable_abandoned_due_slots(&pool).await;
    (pool, lock)
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn s058_bound_slot_release_is_one_atomic_b06_version_and_cursor() {
    let (pool, _lock) = slot_test_pool().await;
    let (author, owner, book) = fixture(&pool, "atomic").await;
    let (chapter, _) = pending(&author, owner, book, 2).await;
    let times = ["09:00".to_owned(), "18:00".to_owned()];
    author
        .replace_book_delayed_schedule(owner, book, true, 1, &times)
        .await
        .unwrap();
    due(&pool, book).await;
    let token = "n".repeat(43);
    let claim = author.claim_due_book_slot(&token).await.unwrap().unwrap();
    assert_eq!(claim.book_id, book, "global claim picked a different book");
    assert_eq!(
        author.bind_book_slot_frontier(&claim, &token).await,
        Ok(BookSlotFrontier::Ready(chapter))
    );
    let before: Option<i64> =
        sqlx::query_scalar("SELECT version_id FROM chapter_publications WHERE chapter_id=$1")
            .bind(chapter)
            .fetch_optional(&pool)
            .await
            .unwrap();
    assert_eq!(before, None, "slot binding cannot publish a chapter");

    // An edit after binding is the current immutable edition to release,
    // never a stale version from a separate prior read.
    let edited_request = save_chapter(SaveChapterRequest {
        book_id: book as u64,
        chapter_id: Some(chapter as u64),
        number: 2,
        expected_revision: 1,
        title: "Переписана до выпуска",
        body: "Новая редакция перед публикацией",
        access: "free",
        price_amount: 0,
        command_key: &format!("{:043x}", ((book as u128) << 32) | 4),
    })
    .unwrap();
    let edited = author
        .edit_unpublished_free_chapter(owner, &edited_request)
        .await
        .unwrap();
    assert_eq!(edited.revision, 2);
    assert_eq!(
        author
            .release_bound_book_slot(&claim, &"p".repeat(43))
            .await,
        Err(AuthorError::Conflict),
        "another worker's token cannot release"
    );
    let result = author
        .release_bound_book_slot(&claim, &token)
        .await
        .unwrap();
    assert_eq!(
        result,
        BookSlotReleaseOutcome::Released {
            chapter_id: chapter,
            version_id: edited.version_id,
        }
    );
    assert_eq!(
        author.release_bound_book_slot(&claim, &token).await,
        Err(AuthorError::Conflict),
        "the completed occurrence cannot re-release on replay"
    );
    let persisted: (String, i64, i64, String) = sqlx::query_as(
        "SELECT c.visibility,p.version_id,f.version_id,v.body_markdown
         FROM chapters c
         JOIN chapter_publications p ON p.chapter_id=c.id
         JOIN chapter_first_release_events f ON f.chapter_id=c.id
         JOIN chapter_versions v ON v.id=p.version_id
         WHERE c.id=$1",
    )
    .bind(chapter)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(persisted.0, "public");
    assert_eq!(persisted.1, edited.version_id);
    assert_eq!(persisted.2, edited.version_id);
    assert_eq!(persisted.3, "Новая редакция перед публикацией");
    let event_count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM chapter_first_release_events WHERE chapter_id=$1")
            .bind(chapter)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(event_count, 1);
    let draft_count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM chapter_working_drafts WHERE chapter_id=$1")
            .bind(chapter)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(draft_count, 0);
    let occurrence: (String, Option<String>, Option<i64>) = sqlx::query_as(
        "SELECT status,processing_token,chapter_id
         FROM book_delayed_publication_occurrences WHERE book_id=$1",
    )
    .bind(book)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(occurrence.0, "completed");
    assert_eq!(occurrence.1, None);
    assert_eq!(occurrence.2, Some(chapter));
    let next_index: i32 = sqlx::query_scalar(
        "SELECT next_slot_index FROM book_delayed_publication_settings WHERE book_id=$1",
    )
    .bind(book)
    .fetch_one(&pool)
    .await
    .unwrap();
    // The initial slot depends on Moscow local time at fixture creation:
    // before 09:00 it is slot 0, between 09:00 and 18:00 slot 1.
    // Advancing the claimed terminal slot wraps to the next day when needed.
    assert_eq!(
        next_index,
        (claim.slot_index + 1) % (times.len() as i32),
        "cursor must advance relative to the claimed slot, not wall-clock fixture time"
    );
    author
        .replace_book_delayed_schedule(owner, book, false, 1, &times)
        .await
        .unwrap();
    pool.close().await;
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn s058_bound_slot_does_not_release_after_hold_or_stale_lease() {
    let (pool, _lock) = slot_test_pool().await;
    let (author, owner, book) = fixture(&pool, "held").await;
    let (chapter, _) = pending(&author, owner, book, 2).await;
    let times = ["09:00".to_owned()];
    author
        .replace_book_delayed_schedule(owner, book, true, 1, &times)
        .await
        .unwrap();
    due(&pool, book).await;
    let token = "q".repeat(43);
    let claim = author.claim_due_book_slot(&token).await.unwrap().unwrap();
    assert_eq!(claim.book_id, book, "global claim picked a different book");
    assert_eq!(
        author.bind_book_slot_frontier(&claim, &token).await,
        Ok(BookSlotFrontier::Ready(chapter))
    );
    sqlx::query("UPDATE chapters SET admin_hold=TRUE WHERE id=$1")
        .bind(chapter)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        author.release_bound_book_slot(&claim, &token).await,
        Ok(BookSlotReleaseOutcome::Blocked {
            chapter_id: chapter,
            reason: "chapter_admin_hold",
        })
    );
    let blocked: (String, String) = sqlx::query_as(
        "SELECT status,last_error_code FROM book_delayed_publication_occurrences
         WHERE book_id=$1",
    )
    .bind(book)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        blocked,
        ("blocked".to_owned(), "chapter_admin_hold".to_owned())
    );
    assert_eq!(
        author.release_bound_book_slot(&claim, &token).await,
        Err(AuthorError::Conflict)
    );
    let events: i64 =
        sqlx::query_scalar("SELECT count(*) FROM chapter_first_release_events WHERE chapter_id=$1")
            .bind(chapter)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(events, 0);

    sqlx::query("UPDATE chapters SET admin_hold=FALSE WHERE id=$1")
        .bind(chapter)
        .execute(&pool)
        .await
        .unwrap();
    author
        .replace_book_delayed_schedule(owner, book, true, 1, &["10:00".to_owned()])
        .await
        .unwrap();
    due(&pool, book).await;
    let next_token = "r".repeat(43);
    let next = author
        .claim_due_book_slot(&next_token)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(next.book_id, book, "global claim picked a different book");
    assert_eq!(
        author.bind_book_slot_frontier(&next, &next_token).await,
        Ok(BookSlotFrontier::Ready(chapter))
    );
    sqlx::query(
        "UPDATE book_delayed_publication_occurrences
         SET processing_lease_expires_at=clock_timestamp()-interval '1 second'
         WHERE book_id=$1 AND schedule_revision=$2",
    )
    .bind(book)
    .bind(next.schedule_revision)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        author.release_bound_book_slot(&next, &next_token).await,
        Err(AuthorError::Conflict),
        "expired worker cannot publish after losing lease"
    );
    // release_bound_book_slot must await the rejected TX rollback. Otherwise
    // this NOWAIT probe can see a leaked Book row lock, and the global worker
    // subsequently returns None because it uses FOR UPDATE SKIP LOCKED.
    let mut lock_probe = pool.begin().await.unwrap();
    let immediately_reclaimable: i64 =
        sqlx::query_scalar("SELECT id FROM books WHERE id=$1 FOR UPDATE NOWAIT")
            .bind(book)
            .fetch_one(&mut *lock_probe)
            .await
            .unwrap();
    assert_eq!(immediately_reclaimable, book);
    lock_probe.rollback().await.unwrap();
    let new_token = "s".repeat(43);
    let retry = author
        .claim_due_book_slot(&new_token)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(retry.book_id, book, "global claim picked a different book");
    assert_eq!(retry.attempt_count, 2);
    assert_eq!(
        author.bind_book_slot_frontier(&retry, &new_token).await,
        Ok(BookSlotFrontier::Ready(chapter))
    );
    assert_eq!(
        author.release_bound_book_slot(&next, &next_token).await,
        Err(AuthorError::Conflict),
        "stale attempt cannot commit while new lease is held"
    );
    let released = author
        .release_bound_book_slot(&retry, &new_token)
        .await
        .unwrap();
    let (released_chapter, released_version) = match released {
        BookSlotReleaseOutcome::Released {
            chapter_id,
            version_id,
        } => (chapter_id, version_id),
        other => panic!("expected atomic B-06 release, got {other:?}"),
    };
    assert_eq!(released_chapter, chapter);
    let persisted_version: i64 =
        sqlx::query_scalar("SELECT version_id FROM chapter_publications WHERE chapter_id=$1")
            .bind(chapter)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(released_version, persisted_version);
    // It has completed and advanced, so the old bound occurrence cannot replay.
    let first_events: i64 =
        sqlx::query_scalar("SELECT count(*) FROM chapter_first_release_events WHERE chapter_id=$1")
            .bind(chapter)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(first_events, 1);
    author
        .replace_book_delayed_schedule(owner, book, false, 1, &times)
        .await
        .unwrap();
    pool.close().await;
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn s058_schedule_diagnostics_separate_due_age_future_and_terminal() {
    // Use real migrated queues and the normal non-DDL application role. Hold
    // the same test lock as the S058 worker fixtures while inserting due work.
    let (pool, _lock) = slot_test_pool().await;
    let (author, owner, book) = fixture(&pool, "diagnostics").await;
    let (future, future_version) = pending(&author, owner, book, 2).await;
    let (due, due_version) = pending(&author, owner, book, 3).await;
    let (cancelled, cancelled_version) = pending(&author, owner, book, 4).await;
    author
        .replace_book_delayed_schedule(owner, book, true, 1, &["09:00".to_owned()])
        .await
        .unwrap();
    let mut tx = pool.begin().await.unwrap();
    sqlx::query(
        "INSERT INTO chapter_scheduled_releases
             (chapter_id,book_id,owner_user_id,version_id,expected_revision,scheduled_at,status,lease_until)
         VALUES
             ($1,$7,$8,$2,1,now()+interval '1 day','pending',NULL),
             ($3,$7,$8,$4,1,TIMESTAMPTZ '2004-01-01 00:00+00','claimed',now()+interval '1 minute'),
             ($5,$7,$8,$6,1,TIMESTAMPTZ '2001-01-01 00:00+00','cancelled',NULL)",
    )
    .bind(future)
    .bind(future_version)
    .bind(due)
    .bind(due_version)
    .bind(cancelled)
    .bind(cancelled_version)
    .bind(book)
    .bind(owner)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE book_delayed_publication_settings
         SET next_slot_at=TIMESTAMPTZ '2002-01-01 00:00+00' WHERE book_id=$1",
    )
    .bind(book)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let actual = author.diagnostic_schedule_counts().await;
    let expected: (i64, i64) = sqlx::query_as(
        "SELECT
           floor(extract(epoch FROM statement_timestamp()-TIMESTAMPTZ '2004-01-01 00:00+00'))::bigint,
           floor(extract(epoch FROM statement_timestamp()-TIMESTAMPTZ '2002-01-01 00:00+00'))::bigint",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE chapter_scheduled_releases SET status='cancelled',lease_until=NULL
         WHERE book_id=$1",
    )
    .bind(book)
    .execute(&pool)
    .await
    .unwrap();
    author
        .replace_book_delayed_schedule(owner, book, false, 1, &["09:00".to_owned()])
        .await
        .unwrap();
    let actual = actual.unwrap();
    assert!(actual.manual_count >= 2);
    assert!(actual.cadence_due_count >= 1);
    assert!((expected.0 - 60..=expected.0).contains(&actual.oldest_manual_due_seconds.unwrap()));
    assert!((expected.1 - 60..=expected.1).contains(&actual.oldest_cadence_due_seconds.unwrap()));
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn s058_reorder_after_binding_reuses_slot_with_a_fresh_lease() {
    let (pool, _lock) = slot_test_pool().await;
    let (author, owner, book) = fixture(&pool, "reorder").await;
    let (two, _) = pending(&author, owner, book, 2).await;
    let (three, version) = pending(&author, owner, book, 3).await;
    let times = ["09:00".to_owned()];
    author
        .replace_book_delayed_schedule(owner, book, true, 1, &times)
        .await
        .unwrap();
    due(&pool, book).await;
    let token = "t".repeat(43);
    let old = author.claim_due_book_slot(&token).await.unwrap().unwrap();
    assert_eq!(old.book_id, book);
    assert_eq!(
        author.bind_book_slot_frontier(&old, &token).await,
        Ok(BookSlotFrontier::Ready(two))
    );
    sqlx::query("UPDATE chapters SET display_order_key=6442450944 WHERE id=$1")
        .bind(three)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        author.release_bound_book_slot(&old, &token).await,
        Ok(BookSlotReleaseOutcome::Blocked {
            chapter_id: two,
            reason: "frontier_changed",
        })
    );
    let next = author.claim_due_book_slot(&token).await.unwrap().unwrap();
    assert_eq!(next.book_id, book);
    assert_eq!(next.target_utc, old.target_utc);
    assert_eq!(next.slot_index, old.slot_index);
    assert_eq!(next.attempt_count, old.attempt_count + 1);
    assert_eq!(
        author.bind_book_slot_frontier(&next, &token).await,
        Ok(BookSlotFrontier::Ready(three))
    );
    assert_eq!(
        author.release_bound_book_slot(&old, &token).await,
        Err(AuthorError::Conflict)
    );
    assert_eq!(
        author.release_bound_book_slot(&next, &token).await,
        Ok(BookSlotReleaseOutcome::Released {
            chapter_id: three,
            version_id: version,
        })
    );
    let emitted: Vec<i64> = sqlx::query_scalar(
        "SELECT chapter_id FROM chapter_first_release_events WHERE chapter_id IN ($1,$2)",
    )
    .bind(two)
    .bind(three)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(emitted, [three]);
    author
        .replace_book_delayed_schedule(owner, book, false, 1, &times)
        .await
        .unwrap();
    pool.close().await;
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn s058_manual_release_pins_first_edition_and_preserves_next_slot() {
    let (pool, _lock) = slot_test_pool().await;
    let (author, owner, book) = fixture(&pool, "manual").await;
    let reviewer: i64 = sqlx::query_scalar(
        "SELECT d.reviewer_user_id FROM books b
         JOIN book_registration_decisions d ON d.id=b.registration_approval_decision_id
         WHERE b.id=$1 AND d.book_id=b.id AND d.outcome='approved'",
    )
    .bind(book)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_ne!(reviewer, owner);
    let mut digest = [0x73; 32];
    digest[..8].copy_from_slice(&book.to_be_bytes());
    sqlx::query(
        "INSERT INTO sessions(user_id,token_hash,expires_at)
         VALUES($1,$2,clock_timestamp()+interval '1 hour')",
    )
    .bind(owner)
    .bind(digest.as_slice())
    .execute(&pool)
    .await
    .unwrap();
    let (two, v2) = pending(&author, owner, book, 2).await;
    let (three, v3) = pending(&author, owner, book, 3).await;
    let first = author.owned_queue_head(owner, book).await.unwrap().unwrap();
    assert_eq!((first.chapter_id, first.version_id), (two, Some(v2)));
    assert_eq!(
        author
            .release_queue_head(owner, &digest, book, (three, 1, v3), true)
            .await,
        Err(AuthorError::Conflict)
    );
    let times = ["09:00".to_owned(), "09:00".to_owned()];
    let before = author
        .replace_book_delayed_schedule(owner, book, true, 1, &times)
        .await
        .unwrap();
    sqlx::query("UPDATE chapters SET display_order_key=6442450944 WHERE id=$1")
        .bind(three)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        author
            .release_queue_head(owner, &digest, book, (two, 1, v2), true)
            .await,
        Err(AuthorError::Conflict)
    );
    assert_eq!(
        author
            .release_queue_head(reviewer, &digest, book, (three, 1, v3), true)
            .await,
        Err(AuthorError::Forbidden)
    );
    author
        .release_queue_head(owner, &digest, book, (three, 1, v3), false)
        .await
        .unwrap();
    assert_eq!(
        author
            .release_queue_head(owner, &digest, book, (three, 1, v3), false)
            .await,
        Err(AuthorError::Conflict)
    );
    let after = author.get_book_delayed_schedule(owner, book).await.unwrap();
    assert_eq!(before, after);
    let next = author.owned_queue_head(owner, book).await.unwrap().unwrap();
    assert_eq!(next.chapter_id, two);
    author
        .replace_book_delayed_schedule(owner, book, false, 1, &times)
        .await
        .unwrap();
    author
        .release_queue_head(owner, &digest, book, (two, 1, v2), false)
        .await
        .unwrap();
    assert!(author
        .owned_queue_head(owner, book)
        .await
        .unwrap()
        .is_none());
    // Returning a released chapter to delay preserves its immutable release
    // history and other public chapters. Both manual and cadence paths work.
    let facts_sql = "SELECT row_to_json(p)::text,row_to_json(f)::text
         FROM chapter_publications p JOIN chapter_first_release_events f
         ON f.chapter_id=p.chapter_id WHERE p.chapter_id=$1";
    let original: (String, String) = sqlx::query_as(facts_sql)
        .bind(three)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        author
            .redelay_published_chapter(reviewer, &digest, book, three, 1, v3)
            .await,
        Err(AuthorError::Forbidden)
    );
    author
        .redelay_published_chapter(owner, &digest, book, three, 1, v3)
        .await
        .unwrap();
    let first = author.owned_queue_head(owner, book).await.unwrap().unwrap();
    assert!(first.republishing);
    assert_eq!(
        (first.chapter_id, first.revision, first.version_id),
        (three, 2, Some(v3))
    );
    let state: (String, bool, i64) = sqlx::query_as(
        "SELECT c.visibility,c.author_republication_pending,p.version_id
         FROM chapters c JOIN chapter_publications p ON p.chapter_id=c.id WHERE c.id=$1",
    )
    .bind(three)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(state, ("draft".to_owned(), true, v3));
    let other: String = sqlx::query_scalar("SELECT visibility FROM chapters WHERE id=$1")
        .bind(two)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(other, "public");
    assert_eq!(
        author
            .release_queue_head(owner, &digest, book, (three, 1, v3), false)
            .await,
        Err(AuthorError::Conflict)
    );
    author
        .release_queue_head(owner, &digest, book, (three, 2, v3), false)
        .await
        .unwrap();
    author
        .redelay_published_chapter(owner, &digest, book, three, 3, v3)
        .await
        .unwrap();
    author
        .replace_book_delayed_schedule(owner, book, true, 1, &times)
        .await
        .unwrap();
    // One deliberately reserved slot is consumed without publishing.
    // The following occurrence uses the same edition and original history.
    sqlx::query("UPDATE chapters SET author_delayed_gap_slots=1 WHERE id=$1")
        .bind(three)
        .execute(&pool)
        .await
        .unwrap();
    due(&pool, book).await;
    let token = "y".repeat(43);
    let skipped = author.claim_due_book_slot(&token).await.unwrap().unwrap();
    assert_eq!(skipped.book_id, book);
    // A closure between claim and binding cannot spend the reserved slot.
    sqlx::query("UPDATE books SET visibility='draft' WHERE id=$1")
        .bind(book)
        .execute(&pool)
        .await
        .unwrap();
    assert!(!author
        .book_slot_claim_is_current(&skipped, &token)
        .await
        .unwrap());
    assert_eq!(
        author.bind_book_slot_frontier(&skipped, &token).await,
        Err(AuthorError::Conflict)
    );
    let remaining_gap: i32 =
        sqlx::query_scalar("SELECT author_delayed_gap_slots FROM chapters WHERE id=$1")
            .bind(three)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(remaining_gap, 1);
    sqlx::query("UPDATE books SET visibility='public' WHERE id=$1")
        .bind(book)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        author.bind_book_slot_frontier(&skipped, &token).await,
        Ok(BookSlotFrontier::Empty)
    );
    let waiting: (String, i32) =
        sqlx::query_as("SELECT visibility,author_delayed_gap_slots FROM chapters WHERE id=$1")
            .bind(three)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(waiting, ("draft".to_owned(), 0));
    due(&pool, book).await;
    let token = "z".repeat(43);
    let claim = author.claim_due_book_slot(&token).await.unwrap().unwrap();
    assert_eq!(claim.book_id, book);
    assert_ne!(claim.slot_index, skipped.slot_index);
    assert_eq!(
        author.bind_book_slot_frontier(&claim, &token).await,
        Ok(BookSlotFrontier::Ready(three))
    );
    // A closure after binding cannot publish or freeze the same occurrence.
    sqlx::query("UPDATE books SET visibility='draft' WHERE id=$1")
        .bind(book)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        author.release_bound_book_slot(&claim, &token).await,
        Err(AuthorError::Conflict)
    );
    let still_waiting: String =
        sqlx::query_scalar("SELECT visibility FROM chapters WHERE id=$1")
            .bind(three)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(still_waiting, "draft");
    sqlx::query("UPDATE books SET visibility='public' WHERE id=$1")
        .bind(book)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        author.release_bound_book_slot(&claim, &token).await,
        Ok(BookSlotReleaseOutcome::Released {
            chapter_id: three,
            version_id: v3,
        })
    );
    let current: (String, String) = sqlx::query_as(facts_sql)
        .bind(three)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(original, current, "release history must not be rewritten");
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM outbox_events WHERE dedupe_key=$1")
        .bind(format!("chapter-published:{three}:{v3}"))
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 1);
    author
        .replace_book_delayed_schedule(owner, book, false, 1, &times)
        .await
        .unwrap();
    pool.close().await;
}
