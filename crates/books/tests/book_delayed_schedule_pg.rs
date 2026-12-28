//! S058 NEwBOO schedule settings: disposable PG only; no worker activation.
use sqlx::PgPool;
use tor_books::{
    repositories::{book_members::PgBookMembers, postgres::PgAuthoring},
    services::authoring::{new_book, AuthorError},
};
use tor_contracts::access::BookRole;

fn times(items: &[&str]) -> Vec<String> {
    items.iter().map(|x| (*x).to_owned()).collect()
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn s058_book_schedule_owner_collaborator_cadence_acl_and_revision() {
    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL");
    assert!(url.ends_with("/tor_ci"), "Never run on production");
    let pool = PgPool::connect(&url).await.expect("disposable postgres");
    let owner: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash,can_create_books)
         VALUES('s058-cadence-owner@tor-ci.example','Owner','$argon2id$test',true)
         ON CONFLICT(email_normalized) DO UPDATE SET display_name=EXCLUDED.display_name,can_create_books=true RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let translator: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash)
         VALUES('s058-cadence-translator@tor-ci.example','Translator','$argon2id$test')
         ON CONFLICT(email_normalized) DO UPDATE SET display_name=EXCLUDED.display_name RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let stranger: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash)
         VALUES('s058-cadence-stranger@tor-ci.example','Stranger','$argon2id$test')
         ON CONFLICT(email_normalized) DO UPDATE SET display_name=EXCLUDED.display_name RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let author = PgAuthoring::new(pool.clone());
    // Book registration claims titles globally in /tor_ci. A stable test
    // title collides with previous scenarios even when source IDs differ.
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let source = format!("tor-ci:s058-book-cadence:{owner}:{nonce}");
    let title = format!("Расписание книги {nonce}");
    let key = format!("{nonce:043x}");
    let book = new_book(&source, "ru", &title, &key).unwrap();
    let book_id = author.create_owned_book(owner, &book).await.unwrap();
    let empty = author
        .get_book_delayed_schedule(owner, book_id)
        .await
        .unwrap();
    assert_eq!(empty.schedule_revision, 0);
    assert!(empty.publication_times.is_empty());
    assert_eq!(
        author.get_book_delayed_schedule(stranger, book_id).await,
        Err(AuthorError::Missing)
    );
    assert_eq!(
        author
            .replace_book_delayed_schedule(stranger, book_id, true, 2, &times(&["09:00"]))
            .await,
        Err(AuthorError::Missing)
    );
    assert_eq!(
        author
            .replace_book_delayed_schedule(owner, book_id, true, 0, &times(&["09:00"]))
            .await,
        Err(AuthorError::Invalid)
    );
    let slots = times(&["09:00", "09:00", "18:00"]);
    let first = author
        .replace_book_delayed_schedule(owner, book_id, true, 2, &slots)
        .await
        .unwrap();
    assert_eq!(first.schedule_revision, 1);
    assert_eq!(first.publication_times, slots);
    assert!(first.next_slot_utc.as_deref().unwrap().ends_with('Z'));
    assert!(first.anchor_date.is_some());
    assert!(first.next_slot_index.is_some());
    assert_eq!(
        author
            .replace_book_delayed_schedule(owner, book_id, true, 2, &slots)
            .await
            .unwrap()
            .schedule_revision,
        1
    );

    PgBookMembers::new(pool.clone())
        .add_collaborator(owner, book_id, translator, BookRole::Translator)
        .await
        .unwrap();
    assert_eq!(
        author
            .get_book_delayed_schedule(translator, book_id)
            .await
            .unwrap(),
        first
    );
    let changed = author
        .replace_book_delayed_schedule(translator, book_id, true, 2, &times(&["10:00"]))
        .await
        .unwrap();
    assert_eq!(changed.schedule_revision, 2);
    assert_eq!(changed.anchor_date, first.anchor_date);
    assert_eq!(changed.publication_times, times(&["10:00"]));
    let disabled = author
        .replace_book_delayed_schedule(owner, book_id, false, 2, &times(&["10:00"]))
        .await
        .unwrap();
    assert_eq!(disabled.schedule_revision, 3);
    assert!(disabled.anchor_date.is_none());
    assert!(disabled.next_slot_utc.is_none());
    assert!(disabled.next_slot_index.is_none());
    sqlx::query("UPDATE book_members SET is_active=FALSE WHERE book_id=$1 AND user_id=$2")
        .bind(book_id)
        .bind(translator)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        author.get_book_delayed_schedule(translator, book_id).await,
        Err(AuthorError::Missing)
    );
    assert_eq!(
        author
            .replace_book_delayed_schedule(translator, book_id, true, 1, &times(&["12:00"]))
            .await,
        Err(AuthorError::Missing)
    );
    let kept = author
        .get_book_delayed_schedule(owner, book_id)
        .await
        .unwrap();
    assert_eq!(kept, disabled);
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM book_delayed_publication_slots WHERE book_id=$1")
            .bind(book_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(count, 1);
    pool.close().await;
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn enot_opening_pg_resolves_distinct_moscow_minutes_across_midnight() {
    use tor_books::services::paid_free_opening::{OpeningCap, PaidOpeningPolicy};

    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL");
    assert!(url.ends_with("/tor_ci"), "never run on production");
    let repo = PgAuthoring::new(PgPool::connect(&url).await.unwrap());
    let late = PaidOpeningPolicy::new(true, 3, 1, "23:50").unwrap();
    let midnight = PaidOpeningPolicy::new(true, 1, 1, "00:00").unwrap();
    let cap = OpeningCap::Unlimited;
    // 2026-12-05 ordinal; 23:50 and next-day midnight MSK are both on
    // December 5 in UTC. The adapter uses the named timezone, not UTC dates.
    let anchor = 20_792;
    let late_utc = 1_796_503_800;
    let midnight_utc = 1_796_504_400;
    assert_eq!(
        repo.plan_paid_free_opening_at(late, anchor, late_utc, cap)
            .await
            .unwrap(),
        Some(late_utc)
    );
    assert_eq!(
        repo.plan_paid_free_opening_at(midnight, anchor, late_utc + 1, cap)
            .await
            .unwrap(),
        Some(midnight_utc)
    );
    assert_eq!(
        repo.plan_paid_free_opening_at(late, anchor, late_utc + 1, cap)
            .await
            .unwrap(),
        Some(late_utc + 86_400)
    );
    assert_eq!(
        repo.plan_paid_free_opening_at(midnight, anchor, midnight_utc, OpeningCap::Remaining(0))
            .await
            .unwrap(),
        None
    );
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn enot_opening_pg_late_poll_and_restart_keep_exact_due_slot_and_budget() {
    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL");
    assert!(url.ends_with("/tor_ci"), "never run on production");
    let pool = PgPool::connect(&url).await.unwrap();
    // The foundation shard shares a database with preceding opening
    // scenarios. Some of their planned slots become due as wall time
    // advances. This test asserts one fixture's exact lease progression,
    // not the ordering of unrelated fixtures in the global queue.
    // Hold those preexisting rows on a separate connection. The real
    // claim query must skip them; never delete or rewrite their history.
    let mut unrelated_slots = pool.begin().await.unwrap();
    let _locked: Vec<i64> = sqlx::query_scalar(
        "SELECT book_id FROM book_paid_free_opening_slots
         WHERE closed_at IS NULL AND policy_invalidated_at IS NULL
           AND verified_chapters<planned_chapters
         ORDER BY book_id,policy_revision,target_at FOR UPDATE",
    )
    .fetch_all(&mut *unrelated_slots)
    .await
    .unwrap();
    let owner: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash,can_create_books)
         VALUES('enot-opening-slot@tor-ci.example','Slot Owner','$argon2id$test',true)
         ON CONFLICT(email_normalized) DO UPDATE SET display_name=EXCLUDED.display_name,can_create_books=true RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let author = PgAuthoring::new(pool.clone());
    let key = "k".repeat(43);
    let req = new_book("tor-ci:paid-opening-slot", "ru", "Opening slot", &key).unwrap();
    let book = author.create_owned_book(owner, &req).await.unwrap();
    // 10:29:00 MSK. The first worker polls eight seconds after it was due.
    let target: i64 = 1_796_542_140;
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM books WHERE id=$1 FOR UPDATE")
        .bind(book)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    assert_eq!(
        PgAuthoring::persist_paid_opening_slot(&mut tx, book, 1, target + 1, 1).await,
        Err(AuthorError::Invalid)
    );
    PgAuthoring::persist_paid_opening_slot(&mut tx, book, 1, target, i32::MAX)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    assert!(author
        .claim_paid_opening_slot_at(target - 1)
        .await
        .unwrap()
        .is_none());
    let (a, b) = tokio::join!(
        author.claim_paid_opening_slot_at(target + 8),
        author.claim_paid_opening_slot_at(target + 8)
    );
    let (a, b) = (a.unwrap(), b.unwrap());
    assert_ne!(a.is_some(), b.is_some());
    let first = a.or(b).unwrap();
    assert_eq!(first.book_id, book);
    assert_eq!(first.target_unix, target);
    assert_eq!(first.claim_epoch, 1);
    assert_eq!(first.planned_chapters, i32::MAX);
    assert_eq!(first.verified_chapters, 0);
    assert_eq!(first.max_work, 20);

    let restarted = PgAuthoring::new(PgPool::connect(&url).await.unwrap());
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM books WHERE id=$1 FOR UPDATE")
        .bind(book)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    PgAuthoring::persist_paid_opening_slot(&mut tx, book, 1, target, i32::MAX)
        .await
        .unwrap();
    assert_eq!(
        PgAuthoring::persist_paid_opening_slot(&mut tx, book, 1, target, 1).await,
        Err(AuthorError::Conflict)
    );
    PgAuthoring::lock_paid_opening_slot_for_commit_at(&mut tx, &first, target + 127)
        .await
        .unwrap();
    assert_eq!(
        PgAuthoring::lock_paid_opening_slot_for_commit_at(&mut tx, &first, target + 128).await,
        Err(AuthorError::Conflict)
    );
    tx.commit().await.unwrap();
    let busy = restarted
        .claim_paid_opening_slot_at(target + 127)
        .await
        .unwrap();
    assert!(busy.is_none());
    let resumed = restarted
        .claim_paid_opening_slot_at(target + 128)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(resumed.claim_epoch, 2);
    assert_eq!(resumed.target_unix, first.target_unix);
    assert_eq!(resumed.policy_revision, first.policy_revision);
    assert_eq!(resumed.planned_chapters, first.planned_chapters);
    assert_eq!(resumed.verified_chapters, 0);
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM books WHERE id=$1 FOR UPDATE")
        .bind(book)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    // Even the old sampled time cannot make the previous epoch current again.
    assert_eq!(
        PgAuthoring::lock_paid_opening_slot_for_commit_at(&mut tx, &first, target + 127).await,
        Err(AuthorError::Conflict)
    );
    PgAuthoring::lock_paid_opening_slot_for_commit_at(&mut tx, &resumed, target + 128)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let (count, verified): (i64, i32) = sqlx::query_as(
        "SELECT count(*),coalesce(sum(verified_chapters),0)::integer
         FROM book_paid_free_opening_slots WHERE book_id=$1",
    )
    .bind(book)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!((count, verified), (1, 0));

    // Disable/supersede a future occurrence without changing its target,
    // creating a fresh budget at that same target, or affecting another book.
    let other_key = "o".repeat(43);
    let req = new_book(
        "tor-ci:paid-opening-slot-other",
        "ru",
        "Other slot",
        &other_key,
    )
    .unwrap();
    let other_book = author.create_owned_book(owner, &req).await.unwrap();
    let live_unix: i64 = sqlx::query_scalar("SELECT extract(epoch FROM clock_timestamp())::bigint")
        .fetch_one(&pool)
        .await
        .unwrap();
    let future = ((live_unix.max(target + 248) / 60) + 10) * 60;
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM books WHERE id=ANY($1) ORDER BY id FOR UPDATE")
        .bind(vec![book, other_book])
        .fetch_all(&mut *tx)
        .await
        .unwrap();
    PgAuthoring::persist_paid_opening_slot(&mut tx, book, 2, future, 3)
        .await
        .unwrap();
    PgAuthoring::persist_paid_opening_slot(&mut tx, other_book, 1, future, 4)
        .await
        .unwrap();
    assert!(
        PgAuthoring::invalidate_paid_opening_slot(&mut tx, book, 2, future)
            .await
            .unwrap()
    );
    assert!(
        !PgAuthoring::invalidate_paid_opening_slot(&mut tx, book, 2, future)
            .await
            .unwrap()
    );
    assert_eq!(
        PgAuthoring::persist_paid_opening_slot(&mut tx, book, 3, future, 3).await,
        Err(AuthorError::Conflict)
    );
    PgAuthoring::persist_paid_opening_slot(&mut tx, book, 2, future, 3)
        .await
        .unwrap();
    // Fence the already leased earlier occurrence without rewriting its history.
    assert!(
        PgAuthoring::invalidate_paid_opening_slot(&mut tx, book, 1, target)
            .await
            .unwrap()
    );
    assert_eq!(
        PgAuthoring::lock_paid_opening_slot_for_commit_at(&mut tx, &resumed, target + 129).await,
        Err(AuthorError::Conflict)
    );
    tx.commit().await.unwrap();

    let (closed_before_target, verified): (bool, i32) = sqlx::query_as(
        "SELECT policy_invalidated_at<target_at,verified_chapters
         FROM book_paid_free_opening_slots WHERE book_id=$1 AND policy_revision=2",
    )
    .bind(book)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(closed_before_target);
    assert_eq!(verified, 0);
    let other_claim = author
        .claim_paid_opening_slot_at(future)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(other_claim.book_id, other_book);
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM books WHERE id=$1 FOR UPDATE")
        .bind(other_book)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    // An injected claim time cannot convince the live wall-clock guard.
    assert_eq!(
        PgAuthoring::lock_paid_opening_slot_for_commit(&mut tx, &other_claim).await,
        Err(AuthorError::Conflict)
    );
    tx.commit().await.unwrap();
    assert!(author
        .claim_paid_opening_slot_at(future + 1)
        .await
        .unwrap()
        .is_none());
    sqlx::query("DELETE FROM book_paid_free_opening_slots WHERE book_id=ANY($1)")
        .bind(vec![book, other_book])
        .execute(&pool)
        .await
        .unwrap();
    unrelated_slots.rollback().await.unwrap();
}
