use super::{
    add, new_book, save_chapter, user_session, AuthorError, PgAuthoring, PgPool, SaveChapterRequest,
};

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn b12_bulk_schedule_change_rejects_stale_and_claimed_members() {
    let url = std::env::var("TEST_DATABASE_URL").expect("PG CI URL");
    assert!(url.ends_with("/tor_ci") && url.contains("127.0.0.1:5432"));
    let pool = PgPool::connect(&url).await.unwrap();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let (owner, digest) = user_session(&pool, "bulk-change-owner", stamp).await;
    let (other, other_digest) = user_session(&pool, "bulk-change-other", stamp).await;
    let repo = PgAuthoring::new(pool.clone());
    let request = new_book(
        &format!("enot-bulk-free-schedule:{stamp}"),
        "ru",
        &format!("ENOT schedule change {stamp}"),
        &"s".repeat(43),
    )
    .unwrap();
    let book = repo.create_owned_book(owner, &request).await.unwrap();
    let _published = add(&repo, owner, book, 1, 'a').await;
    crate::slot_fixture::approve_book(&pool, book).await;
    let mut ids = Vec::new();
    for (number, key) in [(2, 'b'), (3, 'c')] {
        let title = format!("Schedule change fixture {number}");
        let command_key: String = std::iter::repeat_n(key, 43).collect();
        let chapter = save_chapter(SaveChapterRequest {
            book_id: book as u64,
            chapter_id: None,
            number,
            expected_revision: 0,
            title: &title,
            body: "Private through move and cancellation",
            access: "free",
            price_amount: 0,
            command_key: &command_key,
        })
        .unwrap();
        ids.push(
            repo.create_pending_free_chapter(owner, &chapter)
                .await
                .unwrap()
                .chapter_id,
        );
    }
    // Install a real registration decision and satisfy the approval trigger in
    // this disposable fixture. Never relax the review requirement.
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
    .bind(other)
    .execute(&pool)
    .await
    .unwrap();
    let original_deadline: i64 = sqlx::query_scalar(
        "SELECT EXTRACT(EPOCH FROM clock_timestamp()+interval '1 hour')::bigint",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let next_time: String = sqlx::query_scalar(
        "SELECT to_char((now()+interval '4 hours') AT TIME ZONE 'UTC',
                        'YYYY-MM-DD\"T\"HH24:MI')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let single_time: String = sqlx::query_scalar(
        "SELECT to_char((now()+interval '2 hours') AT TIME ZONE 'UTC',
                        'YYYY-MM-DD\"T\"HH24:MI')",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    let initial = repo
        .preview_bulk_free_schedule(owner, book, &ids, original_deadline)
        .await
        .unwrap();
    assert_eq!(
        repo.apply_bulk_free_schedule(owner, &digest, initial.clone())
            .await,
        Ok(2)
    );
    let snapshot = || {
        sqlx::query_as::<_, (i64, String, i64)>(
            "SELECT chapter_id,status,EXTRACT(EPOCH FROM scheduled_at)::bigint
             FROM chapter_scheduled_releases WHERE book_id=$1 ORDER BY chapter_id",
        )
        .bind(book)
        .fetch_all(&pool)
    };
    let before = snapshot().await.unwrap();
    let move_plan = repo
        .preview_bulk_schedule_change(owner, book, &[2, 3], Some(&next_time))
        .await
        .unwrap();
    assert_eq!(snapshot().await.unwrap(), before);
    assert_eq!(
        repo.apply_bulk_schedule_change(owner, &other_digest, move_plan.clone())
            .await,
        Err(AuthorError::Forbidden)
    );
    let one = initial.chapters[1];
    repo.schedule_pending_free_chapter(
        owner,
        book,
        one.chapter_id,
        one.edit_revision,
        one.version_id,
        &single_time,
    )
    .await
    .unwrap();
    let after_one_moved = snapshot().await.unwrap();
    assert_ne!(after_one_moved[1], before[1]);
    assert_eq!(
        repo.apply_bulk_schedule_change(owner, &digest, move_plan)
            .await,
        Err(AuthorError::Conflict)
    );
    assert_eq!(snapshot().await.unwrap(), after_one_moved);
    let fresh_move = repo
        .preview_bulk_schedule_change(owner, book, &[2, 3], Some(&next_time))
        .await
        .unwrap();
    assert_eq!(
        repo.apply_bulk_schedule_change(owner, &digest, fresh_move.clone())
            .await,
        Ok(2)
    );
    assert_eq!(
        repo.apply_bulk_schedule_change(owner, &digest, fresh_move)
            .await,
        Err(AuthorError::Conflict)
    );
    for chapter in &ids {
        let row = repo
            .scheduled_free_chapter(owner, book, *chapter)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            (row.status.as_str(), row.scheduled_utc.as_str()),
            ("pending", next_time.as_str())
        );
    }

    let cancel = repo
        .preview_bulk_schedule_change(owner, book, &[2, 3], None)
        .await
        .unwrap();
    // In the disposable fixture, persist a worker claim before the author confirms.
    sqlx::query(
        "UPDATE chapter_scheduled_releases
         SET status='claimed',claim_generation=claim_generation+1,lease_until=clock_timestamp()+interval '5 minutes'
         WHERE chapter_id=$1",
    )
    .bind(one.chapter_id)
    .execute(&pool)
    .await
    .unwrap();
    let claimed = snapshot().await.unwrap();
    assert_eq!(
        repo.apply_bulk_schedule_change(owner, &digest, cancel)
            .await,
        Err(AuthorError::Conflict)
    );
    assert_eq!(snapshot().await.unwrap(), claimed);
    sqlx::query(
        "UPDATE chapter_scheduled_releases SET status='pending',lease_until=NULL
         WHERE chapter_id=$1",
    )
    .bind(one.chapter_id)
    .execute(&pool)
    .await
    .unwrap();
    let fresh_cancel = repo
        .preview_bulk_schedule_change(owner, book, &[2, 3], None)
        .await
        .unwrap();
    assert_eq!(
        repo.apply_bulk_schedule_change(owner, &digest, fresh_cancel.clone())
            .await,
        Ok(2)
    );
    assert_eq!(
        repo.apply_bulk_schedule_change(owner, &digest, fresh_cancel)
            .await,
        Err(AuthorError::Conflict)
    );
    let cancelled = snapshot().await.unwrap();
    assert!(cancelled.iter().all(|row| row.1 == "cancelled"));
    let effects: (i64, i64) = sqlx::query_as(
        "SELECT
             (SELECT count(*) FROM chapter_publications WHERE chapter_id=ANY($1)),
             (SELECT count(*) FROM chapter_first_release_events WHERE chapter_id=ANY($1))",
    )
    .bind(&ids[..])
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(effects, (0, 0));
}
