//! S058 NEwBOO schedule settings: disposable PG only; no worker activation.
use sqlx::PgPool;
use tor_books::{
    repositories::{book_members::PgBookMembers, postgres::PgAuthoring},
    services::{
        authoring::{new_book, AuthorError},
        owned_book_list::{OwnedBookListSpec, WorkspaceRoleFilter},
    },
};
use tor_contracts::access::BookRole;

fn times(items: &[&str]) -> Vec<String> {
    items.iter().map(|x| (*x).to_owned()).collect()
}

async fn assert_owner_card_matches_queue(author: &PgAuthoring, owner: i64, book: i64) {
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
    // A real translator belongs to the workspace order without gaining
    // ownership; role filters are validated and do not mean Team membership.
    let search = book_id.to_string();
    let spec = OwnedBookListSpec::new(Some(&search), None, None, None, None).unwrap();
    let role = WorkspaceRoleFilter::Translator;
    assert_eq!(
        author
            .list_workspace_book_order(translator, &spec, role)
            .await
            .unwrap(),
        vec![book_id]
    );
    assert!(author
        .list_workspace_book_order(translator, &spec, WorkspaceRoleFilter::Owner)
        .await
        .unwrap()
        .is_empty());
    assert!(author
        .list_owned_book_order(translator, &spec)
        .await
        .unwrap()
        .is_empty());
    assert!(author
        .list_workspace_book_order(stranger, &spec, WorkspaceRoleFilter::All)
        .await
        .unwrap()
        .is_empty());
    let workspace = author
        .hydrate_workspace_book_order(translator, &[book_id], 0, 25, role)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(workspace[0].role, BookRole::Translator);
    assert_eq!(workspace[0].book.id, book_id);
    assert!(author.has_workspace_books(owner).await.unwrap());
    assert!(author.has_workspace_books(translator).await.unwrap());
    assert!(!author.has_workspace_books(i64::MAX).await.unwrap());
    assert!(author
        .workspace_bulk_ids(translator, &[book_id])
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        author.workspace_bulk_ids(owner, &[book_id]).await.unwrap(),
        vec![book_id]
    );
    let facts = author
        .workspace_book_card_facts(translator, &[book_id])
        .await
        .unwrap();
    assert!(facts.contains_key(&book_id));
    let ranks = author
        .workspace_queue_order_keys(translator, &[book_id])
        .await
        .unwrap();
    assert!(ranks.contains_key(&book_id));
    assert!(author
        .hydrate_workspace_book_order(stranger, &[book_id], 0, 25, role)
        .await
        .unwrap()
        .is_none());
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
    assert!(author
        .hydrate_workspace_book_order(translator, &[book_id], 0, 25, role)
        .await
        .unwrap()
        .is_none());
    assert!(author
        .list_workspace_book_order(translator, &spec, role)
        .await
        .unwrap()
        .is_empty());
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

/// The forecast is a read, not a second scheduler or a set of chapter timers.
#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn s058_queue_preview_tracks_duplicate_slots_and_private_reserve() {
    use tor_books::services::authoring::{save_chapter, SaveChapterRequest};

    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL");
    assert!(url.ends_with("/tor_ci"), "Never run on production");
    let pool = PgPool::connect(&url).await.unwrap();
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let owner: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash,can_create_books)
         VALUES($1,'Queue forecast owner','$argon2id$test',true) RETURNING id",
    )
    .bind(format!("queue-preview-{nonce}@example.invalid"))
    .fetch_one(&pool)
    .await
    .unwrap();
    let reviewer: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash)
         VALUES($1,'Independent test reviewer','$argon2id$test') RETURNING id",
    )
    .bind(format!("queue-reviewer-{nonce}@example.invalid"))
    .fetch_one(&pool)
    .await
    .unwrap();
    let author = PgAuthoring::new(pool.clone());
    let request = new_book(
        &format!("tor-ci:s058-queue-preview:{nonce}"),
        "ru",
        &format!("Queue preview {nonce}"),
        &format!("{nonce:043x}"),
    )
    .unwrap();
    let book = author.create_owned_book(owner, &request).await.unwrap();
    for number in 1..=4 {
        let request = save_chapter(SaveChapterRequest {
            book_id: book as u64,
            chapter_id: None,
            number,
            expected_revision: 0,
            title: "Queue preview chapter",
            body: "Test content",
            access: "free",
            price_amount: 0,
            command_key: &format!("{:043x}", ((book as u128) << 32) | number as u128),
        })
        .unwrap();
        if number == 1 {
            author.create_free_chapter(owner, &request).await.unwrap();
            assert_eq!(
                author.release_book(owner, book).await,
                Err(AuthorError::Conflict)
            );
            sqlx::query(
                "WITH approval AS (
                     INSERT INTO book_registration_decisions
                        (book_id,reviewer_user_id,outcome,expected_visibility_revision,
                         resulting_visibility_revision)
                     SELECT id,$2,'approved',visibility_status_revision,visibility_status_revision+1
                     FROM books WHERE id=$1 AND visibility_status='pending_moderation'
                     RETURNING id,book_id,resulting_visibility_revision
                 )
                 UPDATE books b SET visibility_status='active',
                     visibility_status_revision=approval.resulting_visibility_revision,
                     registration_approval_decision_id=approval.id
                 FROM approval WHERE b.id=approval.book_id",
            )
            .bind(book)
            .bind(reviewer)
            .execute(&pool)
            .await
            .unwrap();
        } else {
            author
                .create_pending_free_chapter(owner, &request)
                .await
                .unwrap();
        }
    }
    let paused = author.book_queue_preview(owner, book).await.unwrap();
    assert_eq!(paused.waiting, 3);
    assert!(!paused.schedule.enabled && paused.next_moscow.is_none());

    // Default visibility is fail-closed, even with three saved editions.
    let mut digest = [0x79; 32];
    digest[..8].copy_from_slice(&book.to_be_bytes());
    sqlx::query(
        "INSERT INTO sessions(user_id,token_hash,expires_at)
         VALUES($1,$2,now()+interval '1 hour')",
    )
    .bind(owner)
    .bind(digest.as_slice())
    .execute(&pool)
    .await
    .unwrap();
    let mut policy = author
        .owned_delayed_preview_policy(owner, book)
        .await
        .unwrap();
    assert_eq!(policy.mode, "hidden");
    assert!(author
        .public_delayed_preview(book, None, 0)
        .await
        .unwrap()
        .is_none());
    policy.mode = "next".into();
    policy.count = 2;
    policy.show_dates = true;
    assert_eq!(
        author
            .replace_delayed_preview_policy(reviewer, &digest, book, &policy)
            .await,
        Err(AuthorError::Forbidden)
    );
    policy = author
        .replace_delayed_preview_policy(owner, &digest, book, &policy)
        .await
        .unwrap();
    let upcoming = author
        .public_delayed_preview(book, None, 0)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        upcoming
            .chapters
            .iter()
            .map(|chapter| chapter.number)
            .collect::<Vec<_>>(),
        [2, 3]
    );
    assert!(upcoming
        .chapters
        .iter()
        .all(|chapter| chapter.release_moscow.is_none()));
    assert!(upcoming.next_offset.is_none());
    assert_eq!(
        author.book_queue_preview(reviewer, book).await,
        Err(AuthorError::Missing)
    );
    let slots = times(&["09:00", "09:00", "18:00"]);
    author
        .replace_book_delayed_schedule(owner, book, true, 2, &slots)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE book_delayed_publication_settings
         SET anchor_date=(clock_timestamp() AT TIME ZONE 'Europe/Moscow')::date+1,
             next_slot_at=(((clock_timestamp() AT TIME ZONE 'Europe/Moscow')::date+1)
                 +TIME '09:00') AT TIME ZONE 'Europe/Moscow',
             next_slot_index=1 WHERE book_id=$1",
    )
    .bind(book)
    .execute(&pool)
    .await
    .unwrap();
    let before = author.get_book_delayed_schedule(owner, book).await.unwrap();
    let forecast = author.book_queue_preview(owner, book).await.unwrap();
    assert_eq!(forecast.schedule, before);
    assert_eq!(forecast.waiting, 3);
    assert!(!forecast.blocked);
    assert_eq!(forecast.reserve_days, Some(3));
    assert_owner_card_matches_queue(&author, owner, book).await;
    let summary = author.workspace_overview_queue(owner, &digest).await.unwrap().unwrap();
    assert_eq!(summary.waiting_enabled, forecast.waiting);
    assert_eq!(summary.low_reserve, 0);
    assert_eq!(summary.moderation, 0);
    assert!(author.workspace_overview_queue(reviewer, &digest).await.unwrap().is_none());
    assert!(author
        .owned_book_card_facts(reviewer, &[book])
        .await
        .unwrap()
        .is_empty());
    let expected: (String, String) = sqlx::query_as(
        "SELECT to_char(next_slot_at AT TIME ZONE 'Europe/Moscow','DD.MM.YYYY HH24:MI'),
                to_char(anchor_date+2+TIME '09:00','DD.MM.YYYY HH24:MI')
         FROM book_delayed_publication_settings WHERE book_id=$1",
    )
    .bind(book)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(forecast.next_moscow.as_deref(), Some(expected.0.as_str()));
    assert_eq!(forecast.last_moscow.as_deref(), Some(expected.1.as_str()));
    // A paginated owner view ignores the public N-window and uses the same
    // canonical rank even if the released first chapter occupies page one.
    let first_page = author
        .public_owner_toc_page(owner, book, &digest, None, 2)
        .await
        .unwrap();
    assert_eq!(first_page.chapters.len(), 2);
    assert!(!first_page.chapters[0].in_delayed_queue);
    assert!(first_page.chapters[1].in_delayed_queue);
    assert_eq!(
        first_page.chapters[1].queue_date_moscow.as_deref(),
        Some(expected.0.as_str())
    );
    let after = first_page
        .next
        .map(|cursor| (cursor, first_page.display_order_revision));
    let second_page = author
        .public_owner_toc_page(owner, book, &digest, after, 2)
        .await
        .unwrap();
    assert_eq!(second_page.chapters.len(), 2);
    assert_eq!(
        second_page.chapters[1].queue_date_moscow.as_deref(),
        Some(expected.1.as_str())
    );
    let upcoming = author
        .public_delayed_preview(book, None, 0)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(upcoming.chapters.len(), 2);
    assert_eq!(
        upcoming.chapters[0].release_moscow.as_deref(),
        Some(expected.0.as_str())
    );
    assert!(upcoming.chapters[1]
        .release_moscow
        .as_deref()
        .unwrap()
        .ends_with("18:00"));
    let stale = policy.clone();
    policy.mode = "all".into();
    policy = author
        .replace_delayed_preview_policy(owner, &digest, book, &policy)
        .await
        .unwrap();
    assert_eq!(
        author
            .replace_delayed_preview_policy(owner, &digest, book, &stale)
            .await,
        Err(AuthorError::Conflict)
    );
    let upcoming = author
        .public_delayed_preview(book, None, 0)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(upcoming.chapters.len(), 3);
    assert_eq!(
        upcoming.chapters[2].release_moscow.as_deref(),
        Some(expected.1.as_str())
    );
    assert_eq!(
        author.get_book_delayed_schedule(owner, book).await.unwrap(),
        before
    );
    // Move the middle waiting chapter: the preceding slot is unchanged,
    // the selected chapter and the suffix move together across a cadence day.
    let target: String = sqlx::query_scalar(
        "SELECT to_char(anchor_date+2+TIME '09:00','YYYY-MM-DD\"T\"HH24:MI')
         FROM book_delayed_publication_settings WHERE book_id=$1",
    )
    .bind(book)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        author
            .move_delayed_queue_chapter(
                reviewer,
                &digest,
                book,
                3,
                before.schedule_revision,
                &target
            )
            .await,
        Err(AuthorError::Forbidden)
    );
    author
        .move_delayed_queue_chapter(owner, &digest, book, 3, before.schedule_revision, &target)
        .await
        .unwrap();
    let moved = author
        .public_delayed_preview(book, None, 0)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        moved.chapters[0].release_moscow.as_deref(),
        Some(expected.0.as_str())
    );
    assert_eq!(
        moved.chapters[1].release_moscow.as_deref(),
        Some(expected.1.as_str())
    );
    assert_eq!(
        moved.chapters[2].release_moscow.as_deref(),
        Some(expected.1.as_str())
    );
    let gap: i32 = sqlx::query_scalar(
        "SELECT author_delayed_gap_slots FROM chapters WHERE book_id=$1 AND chapter_no=3",
    )
    .bind(book)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(gap, 1);
    let moved_schedule = author.get_book_delayed_schedule(owner, book).await.unwrap();
    assert_eq!(
        moved_schedule.schedule_revision,
        before.schedule_revision + 1
    );
    assert_eq!(moved_schedule.next_slot_utc, before.next_slot_utc);
    assert_owner_card_matches_queue(&author, owner, book).await;
    assert_eq!(
        author
            .move_delayed_queue_chapter(owner, &digest, book, 3, before.schedule_revision, &target)
            .await,
        Err(AuthorError::Conflict)
    );
    let back: String = sqlx::query_scalar(
        "SELECT to_char(anchor_date+TIME '18:00','YYYY-MM-DD\"T\"HH24:MI')
         FROM book_delayed_publication_settings WHERE book_id=$1",
    )
    .bind(book)
    .fetch_one(&pool)
    .await
    .unwrap();
    author
        .move_delayed_queue_chapter(
            owner,
            &digest,
            book,
            3,
            moved_schedule.schedule_revision,
            &back,
        )
        .await
        .unwrap();
    let restored = author
        .public_delayed_preview(book, None, 0)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(restored, upcoming);
    sqlx::query("UPDATE chapters SET admin_hold=TRUE WHERE book_id=$1 AND chapter_no=2")
        .bind(book)
        .execute(&pool)
        .await
        .unwrap();
    let blocked = author.book_queue_preview(owner, book).await.unwrap();
    assert!(blocked.blocked && blocked.next_moscow.is_none());
    assert_owner_card_matches_queue(&author, owner, book).await;
    let upcoming = author
        .public_delayed_preview(book, None, 0)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        upcoming
            .chapters
            .iter()
            .map(|chapter| chapter.number)
            .collect::<Vec<_>>(),
        [3, 4]
    );
    assert!(upcoming
        .chapters
        .iter()
        .all(|chapter| chapter.release_moscow.is_none()));
    policy.mode = "hidden".into();
    author
        .replace_delayed_preview_policy(owner, &digest, book, &policy)
        .await
        .unwrap();
    assert!(author
        .public_delayed_preview(book, None, 0)
        .await
        .unwrap()
        .is_none());
    author
        .replace_book_delayed_schedule(owner, book, false, 2, &slots)
        .await
        .unwrap();
    let paused = author.book_queue_preview(owner, book).await.unwrap();
    assert_eq!(paused.waiting, 3);
    assert!(paused.next_moscow.is_none() && paused.last_moscow.is_none());
    assert_owner_card_matches_queue(&author, owner, book).await;
    let summary = author.workspace_overview_queue(owner, &digest).await.unwrap().unwrap();
    assert_eq!(summary.waiting_enabled, 0);
    assert_eq!(summary.low_reserve, 0);
    // Existing individual deadlines remain valid until explicit adoption.
    sqlx::query("UPDATE chapters SET admin_hold=FALSE WHERE book_id=$1 AND chapter_no=2")
        .bind(book)
        .execute(&pool)
        .await
        .unwrap();
    let (chapter, version, revision): (i64, i64, i64) = sqlx::query_as(
        "SELECT c.id,d.version_id,c.edit_revision FROM chapters c
         JOIN chapter_working_drafts d ON d.chapter_id=c.id
         WHERE c.book_id=$1 AND c.chapter_no=2",
    )
    .bind(book)
    .fetch_one(&pool)
    .await
    .unwrap();
    let utc: String = sqlx::query_scalar(
        "SELECT to_char((now()+interval '1 hour') AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    author
        .schedule_pending_free_chapter(owner, book, chapter, revision, version, &utc)
        .await
        .unwrap();
    let old = author.book_queue_preview(owner, book).await.unwrap();
    assert_eq!(old.legacy_schedules, 1);
    let rev = old.schedule.schedule_revision;
    assert_eq!(
        author
            .adopt_legacy_delayed_schedules(reviewer, &digest, book, rev, 1)
            .await,
        Err(AuthorError::Forbidden)
    );
    assert_eq!(
        author
            .adopt_legacy_delayed_schedules(owner, &digest, book, rev, 2)
            .await,
        Err(AuthorError::Conflict)
    );
    sqlx::query(
        "UPDATE chapter_scheduled_releases SET status='claimed',claim_generation=claim_generation+1,
         lease_until=now()+interval '5 minutes' WHERE chapter_id=$1",
    )
    .bind(chapter)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        author
            .adopt_legacy_delayed_schedules(owner, &digest, book, rev, 1)
            .await,
        Err(AuthorError::Conflict)
    );
    sqlx::query(
        "UPDATE chapter_scheduled_releases SET status='pending',lease_until=NULL WHERE chapter_id=$1",
    )
    .bind(chapter)
    .execute(&pool)
    .await
    .unwrap();
    author
        .adopt_legacy_delayed_schedules(owner, &digest, book, rev, 1)
        .await
        .unwrap();
    let status: (String, String, i64) = sqlx::query_as(
        "SELECT c.visibility,s.status,d.version_id FROM chapters c
         JOIN chapter_working_drafts d ON d.chapter_id=c.id
         JOIN chapter_scheduled_releases s ON s.chapter_id=c.id WHERE c.id=$1",
    )
    .bind(chapter)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(status, ("draft".into(), "cancelled".into(), version));
    let after = author.book_queue_preview(owner, book).await.unwrap();
    assert_eq!(after.legacy_schedules, 0);
    assert_eq!(after.waiting, 3);
    assert!(!after.schedule.enabled);
    assert!(after.next_moscow.is_none());
    assert_eq!(
        author
            .adopt_legacy_delayed_schedules(owner, &digest, book, rev, 1)
            .await,
        Err(AuthorError::Conflict)
    );
    pool.close().await;
}
