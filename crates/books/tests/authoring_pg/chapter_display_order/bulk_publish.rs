use super::{
    add, new_book, save_chapter, user_session, AuthorError, PgAuthoring, PgPool, SaveChapterRequest,
};

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn b12_bulk_free_publish_is_atomic_if_one_reviewed_edition_changes() {
    let url = std::env::var("TEST_DATABASE_URL").expect("PG CI URL");
    assert!(url.ends_with("/tor_ci") && url.contains("127.0.0.1:5432"));
    let pool = PgPool::connect(&url).await.unwrap();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let (owner, digest) = user_session(&pool, "bulk-publish-owner", stamp).await;
    let (other, other_digest) = user_session(&pool, "bulk-publish-other", stamp).await;
    let repo = PgAuthoring::new(pool.clone());
    let request = new_book(
        &format!("enot-bulk-free-schedule:{stamp}"),
        "ru",
        &format!("ENOT publication {stamp}"),
        &"s".repeat(43),
    )
    .unwrap();
    let book = repo.create_owned_book(owner, &request).await.unwrap();
    let published = add(&repo, owner, book, 1, 'a').await;
    crate::slot_fixture::approve_book(&pool, book).await;
    let mut ids = Vec::new();
    for (number, key) in [(2, 'b'), (3, 'c')] {
        let title = format!("Publication fixture {number}");
        let command_key: String = std::iter::repeat_n(key, 43).collect();
        let chapter = save_chapter(SaveChapterRequest {
            book_id: book as u64,
            chapter_id: None,
            number,
            expected_revision: 0,
            title: &title,
            body: "Private until the explicitly reviewed group is released",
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
    let publication_state = || {
        sqlx::query_as::<_, (i64, i64, i64)>(
            "SELECT
                 (SELECT count(*) FROM chapter_publications WHERE chapter_id=ANY($1)),
                 (SELECT count(*) FROM chapter_first_release_events WHERE chapter_id=ANY($1)),
                 (SELECT count(*) FROM outbox_events WHERE aggregate_kind='chapter'
                    AND aggregate_id=ANY($1)
                    AND event_type IN ('ChapterPublished','GuestPrefixPrepare'))",
        )
        .bind(&ids[..])
        .fetch_one(&pool)
    };
    assert_eq!(
        repo.preview_bulk_free_publish(other, book, &[2, 3]).await,
        Err(AuthorError::Missing)
    );
    assert_eq!(
        repo.preview_bulk_free_publish(owner, book, &[1, 2]).await,
        Err(AuthorError::Conflict)
    );
    let preview = repo
        .preview_bulk_free_publish(owner, book, &[2, 3])
        .await
        .unwrap();
    assert_eq!(publication_state().await.unwrap(), (0, 0, 0));
    assert_eq!(
        repo.apply_bulk_free_publish(owner, &other_digest, preview.clone())
            .await,
        Err(AuthorError::Forbidden)
    );
    let changed = preview.chapters[1];
    let edit = save_chapter(SaveChapterRequest {
        book_id: book as u64,
        chapter_id: Some(changed.chapter_id as u64),
        number: changed.chapter_no,
        expected_revision: changed.edit_revision,
        title: "Edition changed after preview",
        body: "Do not publish either chapter from a stale group review.",
        access: "free",
        price_amount: 0,
        command_key: &"g".repeat(43),
    })
    .unwrap();
    let newer = repo
        .edit_unpublished_free_chapter(owner, &edit)
        .await
        .unwrap();
    assert_ne!(newer.version_id, changed.version_id);
    assert_eq!(
        repo.apply_bulk_free_publish(owner, &digest, preview.clone())
            .await,
        Err(AuthorError::Conflict)
    );
    assert_eq!(publication_state().await.unwrap(), (0, 0, 0));
    let fresh = repo
        .preview_bulk_free_publish(owner, book, &[2, 3])
        .await
        .unwrap();
    assert_eq!(fresh.chapters[1].version_id, newer.version_id);
    let (a, b) = tokio::join!(
        repo.apply_bulk_free_publish(owner, &digest, fresh.clone()),
        repo.apply_bulk_free_publish(owner, &digest, fresh.clone())
    );
    assert!(matches!(
        (a, b),
        (Ok(2), Err(AuthorError::Conflict)) | (Err(AuthorError::Conflict), Ok(2))
    ));
    let pointers: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT chapter_id,version_id FROM chapter_publications WHERE chapter_id=ANY($1)
         ORDER BY chapter_id",
    )
    .bind(&ids[..])
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        pointers,
        fresh
            .chapters
            .iter()
            .map(|row| (row.chapter_id, row.version_id))
            .collect::<Vec<_>>()
    );
    let (reader_pointers, release_facts, queued) = publication_state().await.unwrap();
    assert_eq!((reader_pointers, release_facts), (2, 2));
    assert!(queued >= 2);
    let notifications: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM outbox_events WHERE aggregate_kind='chapter'
         AND aggregate_id=ANY($1) AND event_type='ChapterPublished'",
    )
    .bind(&ids[..])
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(notifications, 2);
    assert!(!ids.contains(&published));
}
