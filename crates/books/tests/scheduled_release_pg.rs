//! S058: real PostgreSQL lifecycle. Only disposable tor_ci.
#[path = "authoring_pg/slot_fixture.rs"]
mod slot_fixture;

use sqlx::PgPool;

#[path = "scheduled_release_pg/paid_opening_settings.rs"]
mod paid_opening_settings;
use tor_books::repositories::postgres::DueReleaseOutcome;
use tor_books::{
    repositories::postgres::PgAuthoring,
    services::authoring::{new_book, save_chapter, AuthorError, SaveChapterRequest},
};

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn scheduled_free_release_is_owner_only_cancelable_and_exactly_once() {
    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL");
    assert!(url.ends_with("/tor_ci"), "never use production");
    let pool = PgPool::connect(&url).await.expect("PostgreSQL");
    let author = PgAuthoring::new(pool.clone());
    author.probe_scheduled_releases().await.unwrap();
    let owner: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash,can_create_books)
         VALUES('s058-owner@tor-ci.example','S058 Owner','$argon2id$test',true)
         ON CONFLICT(email_normalized) DO UPDATE SET display_name=EXCLUDED.display_name,can_create_books=true
         RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let outsider: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash)
         VALUES('s058-outsider@tor-ci.example','S058 Outsider','$argon2id$test')
         ON CONFLICT(email_normalized) DO UPDATE SET display_name=EXCLUDED.display_name
         RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let book = new_book(
        &format!("tor-ci:s058:{owner}:{nonce}"),
        "ru",
        "Проверка отложенного выпуска",
        &"a".repeat(43),
    )
    .unwrap();
    let book_id = author.create_owned_book(owner, &book).await.unwrap();
    let first = save_chapter(SaveChapterRequest {
        book_id: book_id as u64,
        chapter_id: None,
        number: 1,
        expected_revision: 0,
        title: "Первая глава",
        body: "Публичное начало",
        access: "free",
        price_amount: 0,
        command_key: &"b".repeat(43),
    })
    .unwrap();
    author.create_free_chapter(owner, &first).await.unwrap();
    slot_fixture::approve_book(&pool, book_id).await;
    let next = save_chapter(SaveChapterRequest {
        book_id: book_id as u64,
        chapter_id: None,
        number: 2,
        expected_revision: 0,
        title: "Вторая глава",
        body: "Секрет до срока",
        access: "free",
        price_amount: 0,
        command_key: &"c".repeat(43),
    })
    .unwrap();
    let saved = author
        .create_pending_free_chapter(owner, &next)
        .await
        .unwrap();
    let utc: String = sqlx::query_scalar(
        "SELECT to_char((now()+interval '1 hour') AT TIME ZONE 'UTC',
                'YYYY-MM-DD\"T\"HH24:MI')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        author
            .schedule_pending_free_chapter(
                outsider,
                book_id,
                saved.chapter_id,
                1,
                saved.version_id,
                &utc
            )
            .await,
        Err(AuthorError::Missing)
    );
    assert_eq!(
        author
            .schedule_pending_free_chapter(
                owner,
                book_id,
                saved.chapter_id,
                2,
                saved.version_id,
                &utc
            )
            .await,
        Err(AuthorError::Conflict)
    );
    author
        .schedule_pending_free_chapter(owner, book_id, saved.chapter_id, 1, saved.version_id, &utc)
        .await
        .unwrap();
    let schedule = author
        .scheduled_free_chapter(owner, book_id, saved.chapter_id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(schedule.status, "pending");
    assert!(author
        .scheduled_free_chapter(outsider, book_id, saved.chapter_id)
        .await
        .unwrap()
        .is_none());
    let before: Option<i64> =
        sqlx::query_scalar("SELECT version_id FROM chapter_publications WHERE chapter_id=$1")
            .bind(saved.chapter_id)
            .fetch_optional(&pool)
            .await
            .unwrap();
    assert_eq!(before, None, "scheduling does not publish");
    assert_eq!(
        author
            .cancel_scheduled_free_chapter(outsider, book_id, saved.chapter_id)
            .await,
        Err(AuthorError::Missing)
    );
    author
        .cancel_scheduled_free_chapter(owner, book_id, saved.chapter_id)
        .await
        .unwrap();
    assert_eq!(
        author
            .scheduled_free_chapter(owner, book_id, saved.chapter_id)
            .await
            .unwrap()
            .unwrap()
            .status,
        "cancelled"
    );
    author
        .schedule_pending_free_chapter(owner, book_id, saved.chapter_id, 1, saved.version_id, &utc)
        .await
        .unwrap();
    // Advance only the disposable fixture's deadline, no wall-clock waiting.
    sqlx::query(
        "UPDATE chapter_scheduled_releases
         SET scheduled_at=now()-interval '1 second' WHERE chapter_id=$1",
    )
    .bind(saved.chapter_id)
    .execute(&pool)
    .await
    .unwrap();
    let other = author.clone();
    let (a, b) = tokio::join!(
        author.process_one_due_scheduled_release(),
        other.process_one_due_scheduled_release(),
    );
    let found = [a.unwrap(), b.unwrap()];
    assert!(found.iter().any(|v| matches!(
        v, Some((id,DueReleaseOutcome::Published)) if *id==saved.chapter_id
    )));
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM chapter_first_release_events WHERE chapter_id=$1")
            .bind(saved.chapter_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(count, 1, "two workers cannot notify twice");
    let version: i64 =
        sqlx::query_scalar("SELECT version_id FROM chapter_publications WHERE chapter_id=$1")
            .bind(saved.chapter_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(version, saved.version_id);
    assert_eq!(
        author
            .scheduled_free_chapter(owner, book_id, saved.chapter_id)
            .await
            .unwrap()
            .unwrap()
            .status,
        "published"
    );
    assert_eq!(
        author
            .cancel_scheduled_free_chapter(owner, book_id, saved.chapter_id)
            .await,
        Err(AuthorError::Conflict)
    );

    let third = save_chapter(SaveChapterRequest {
        book_id: book_id as u64,
        chapter_id: None,
        number: 3,
        expected_revision: 0,
        title: "Третья глава",
        body: "Старый скрытый вариант",
        access: "free",
        price_amount: 0,
        command_key: &"d".repeat(43),
    })
    .unwrap();
    let saved3 = author
        .create_pending_free_chapter(owner, &third)
        .await
        .unwrap();
    author
        .schedule_pending_free_chapter(
            owner,
            book_id,
            saved3.chapter_id,
            1,
            saved3.version_id,
            &utc,
        )
        .await
        .unwrap();
    let update = save_chapter(SaveChapterRequest {
        book_id: book_id as u64,
        chapter_id: Some(saved3.chapter_id as u64),
        number: 3,
        expected_revision: 1,
        title: "Третья глава исправлена",
        body: "Новый текст без автопубликации",
        access: "free",
        price_amount: 0,
        command_key: &"e".repeat(43),
    })
    .unwrap();
    let newer = author
        .edit_unpublished_free_chapter(owner, &update)
        .await
        .unwrap();
    assert_ne!(newer.version_id, saved3.version_id);
    sqlx::query(
        "UPDATE chapter_scheduled_releases
                 SET scheduled_at=now()-interval '1 second' WHERE chapter_id=$1",
    )
    .bind(saved3.chapter_id)
    .execute(&pool)
    .await
    .unwrap();
    let processed = author.process_one_due_scheduled_release().await.unwrap();
    assert_eq!(
        processed,
        Some((saved3.chapter_id, DueReleaseOutcome::Stale))
    );
    assert_eq!(
        author
            .scheduled_free_chapter(owner, book_id, saved3.chapter_id)
            .await
            .unwrap()
            .unwrap()
            .status,
        "stale"
    );
    let none: Option<i64> =
        sqlx::query_scalar("SELECT version_id FROM chapter_publications WHERE chapter_id=$1")
            .bind(saved3.chapter_id)
            .fetch_optional(&pool)
            .await
            .unwrap();
    assert!(
        none.is_none(),
        "edited version cannot be released by old schedule"
    );

    // A manual first release before the deadline must not create a second
    // first-release event when the delayed worker later observes the schedule.
    let fourth = save_chapter(SaveChapterRequest {
        book_id: book_id as u64,
        chapter_id: None,
        number: 4,
        expected_revision: 0,
        title: "Четвертая глава",
        body: "Ручной выпуск до назначенного срока",
        access: "free",
        price_amount: 0,
        command_key: &"f".repeat(43),
    })
    .unwrap();
    let saved4 = author
        .create_pending_free_chapter(owner, &fourth)
        .await
        .unwrap();
    author
        .schedule_pending_free_chapter(
            owner,
            book_id,
            saved4.chapter_id,
            1,
            saved4.version_id,
            &utc,
        )
        .await
        .unwrap();
    author
        .release_pending_free_chapter(owner, book_id, saved4.chapter_id, 1, saved4.version_id)
        .await
        .unwrap();
    sqlx::query(
        "UPDATE chapter_scheduled_releases
         SET scheduled_at=now()-interval '1 second' WHERE chapter_id=$1",
    )
    .bind(saved4.chapter_id)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        author.process_one_due_scheduled_release().await.unwrap(),
        Some((saved4.chapter_id, DueReleaseOutcome::Published))
    );
    let manual_release_events: i64 =
        sqlx::query_scalar("SELECT count(*) FROM chapter_first_release_events WHERE chapter_id=$1")
            .bind(saved4.chapter_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        manual_release_events, 1,
        "manual release plus worker replay must emit only one event"
    );

    // Simulate a worker crash after claiming a due schedule. Cancellation
    // cannot pretend to succeed during a live lease, and expiry permits retry.
    let fifth = save_chapter(SaveChapterRequest {
        book_id: book_id as u64,
        chapter_id: None,
        number: 5,
        expected_revision: 0,
        title: "Пятая глава",
        body: "Восстановление после прерванного задания",
        access: "free",
        price_amount: 0,
        command_key: &"g".repeat(43),
    })
    .unwrap();
    let saved5 = author
        .create_pending_free_chapter(owner, &fifth)
        .await
        .unwrap();
    author
        .schedule_pending_free_chapter(
            owner,
            book_id,
            saved5.chapter_id,
            1,
            saved5.version_id,
            &utc,
        )
        .await
        .unwrap();
    sqlx::query(
        "UPDATE chapter_scheduled_releases
         SET status='claimed',claim_generation=1,
             lease_until=now()+interval '5 minutes',
             scheduled_at=now()-interval '1 second'
         WHERE chapter_id=$1",
    )
    .bind(saved5.chapter_id)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        author
            .cancel_scheduled_free_chapter(owner, book_id, saved5.chapter_id)
            .await,
        Err(AuthorError::Conflict)
    );
    assert_eq!(
        author.process_one_due_scheduled_release().await.unwrap(),
        None
    );
    sqlx::query(
        "UPDATE chapter_scheduled_releases
         SET lease_until=now()-interval '1 second' WHERE chapter_id=$1",
    )
    .bind(saved5.chapter_id)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        author.process_one_due_scheduled_release().await.unwrap(),
        Some((saved5.chapter_id, DueReleaseOutcome::Published))
    );
    let recovered_release_events: i64 =
        sqlx::query_scalar("SELECT count(*) FROM chapter_first_release_events WHERE chapter_id=$1")
            .bind(saved5.chapter_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        recovered_release_events, 1,
        "expired lease must recover exactly one publication event"
    );
    pool.close().await;
}

#[tokio::test]
#[ignore = "requires disposable local PG18 tor_ci"]
async fn enot_opening_resumes_committed_progress_inside_same_epoch() {
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    assert!(url.starts_with("postgresql://tor_app:") && url.ends_with("@127.0.0.1:5432/tor_ci"));
    assert_eq!(std::env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
    let pool = PgPool::connect(&url).await.unwrap();
    let author = PgAuthoring::new(pool.clone());
    let book: i64 = sqlx::query_scalar(
        "INSERT INTO books(source_identity,target_language,title,visibility,access_level)
         VALUES('ci:two-paid-openings-resume','ru','Two openings','public','basic') RETURNING id",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let now: i64 =
        sqlx::query_scalar("SELECT floor(extract(epoch FROM clock_timestamp()))::bigint")
            .fetch_one(&pool)
            .await
            .unwrap();
    let target = now / 60 * 60 - 60;
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM books WHERE id=$1 FOR UPDATE")
        .bind(book)
        .execute(&mut *tx)
        .await
        .unwrap();
    PgAuthoring::persist_paid_opening_slot(&mut tx, book, 1, target, 2)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    let claim = author
        .claim_paid_opening_slot_at(now)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(claim.book_id, book);
    assert_eq!(claim.max_work, 2);
    // This isolated scheduler fixture substitutes only the persisted progress
    // of an already committed opening; it does not publish or debit a chapter.
    sqlx::query("UPDATE book_paid_free_opening_slots SET verified_chapters=1 WHERE book_id=$1")
        .bind(book)
        .execute(&pool)
        .await
        .unwrap();
    assert!(author
        .claim_paid_opening_slot_at(now + 1)
        .await
        .unwrap()
        .is_none());
    let resumed = author
        .resume_paid_opening_claim(&claim)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(resumed.claim_epoch, claim.claim_epoch);
    assert_eq!(resumed.target_unix, target);
    assert_eq!(resumed.verified_chapters, 1);
    assert_eq!(resumed.max_work, 1);
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM books WHERE id=$1 FOR UPDATE")
        .bind(book)
        .execute(&mut *tx)
        .await
        .unwrap();
    assert_eq!(
        PgAuthoring::lock_paid_opening_slot_for_commit(&mut tx, &claim).await,
        Err(AuthorError::Conflict)
    );
    PgAuthoring::lock_paid_opening_slot_for_commit(&mut tx, &resumed)
        .await
        .unwrap();
    tx.rollback().await.unwrap();
    sqlx::query(
        "UPDATE book_paid_free_opening_slots SET lease_expires_at=to_timestamp($2::bigint)
         WHERE book_id=$1",
    )
    .bind(book)
    .bind(now - 1)
    .execute(&pool)
    .await
    .unwrap();
    assert!(author
        .resume_paid_opening_claim(&resumed)
        .await
        .unwrap()
        .is_none());
    let reclaimed = author
        .claim_paid_opening_slot_at(now)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(reclaimed.verified_chapters, 1);
    assert_eq!(reclaimed.claim_epoch, claim.claim_epoch + 1);
    assert!(author
        .resume_paid_opening_claim(&resumed)
        .await
        .unwrap()
        .is_none());
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM books WHERE id=$1 FOR UPDATE")
        .bind(book)
        .execute(&mut *tx)
        .await
        .unwrap();
    assert!(
        PgAuthoring::invalidate_paid_opening_slot(&mut tx, book, 1, target)
            .await
            .unwrap()
    );
    tx.commit().await.unwrap();
    assert!(author
        .resume_paid_opening_claim(&reclaimed)
        .await
        .unwrap()
        .is_none());
    use std::io::Write;
    writeln!(
        std::io::stdout().lock(),
        "ENOT_OPENING_RESUMES_PROGRESS_WITHOUT_RENEWING_OR_INHERITING_A_LEASE_OK"
    )
    .unwrap();
}
