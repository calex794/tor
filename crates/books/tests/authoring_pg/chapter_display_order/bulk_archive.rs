use super::{
    add, new_book, save_chapter, user_session, AuthorError, PgAuthoring, PgPool, SaveChapterRequest,
};
use tor_books::repositories::postgres::BulkDraftArchiveAction::{Archive, Restore};

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn b12_bulk_author_draft_archive_is_reversible_and_never_releases() {
    let url = std::env::var("TEST_DATABASE_URL").expect("PG CI URL");
    assert!(url.ends_with("/tor_ci") && url.contains("127.0.0.1:5432"));
    let pool = PgPool::connect(&url).await.unwrap();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let (owner, digest) = user_session(&pool, "draft-archive-owner", stamp).await;
    let (other, other_digest) = user_session(&pool, "draft-archive-other", stamp).await;
    let repo = PgAuthoring::new(pool.clone());
    let request = new_book(
        &format!("enot-bulk-free-schedule:{stamp}"),
        "ru",
        &format!("ENOT draft archive {stamp}"),
        &"s".repeat(43),
    )
    .unwrap();
    let book = repo.create_owned_book(owner, &request).await.unwrap();
    let published = add(&repo, owner, book, 1, 'a').await;
    crate::slot_fixture::approve_book(&pool, book).await;
    let mut ids = Vec::new();
    for (number, key) in [(2, 'b'), (3, 'c')] {
        let title = format!("Archive fixture {number}");
        let command_key: String = std::iter::repeat_n(key, 43).collect();
        let chapter = save_chapter(SaveChapterRequest {
            book_id: book as u64,
            chapter_id: None,
            number,
            expected_revision: 0,
            title: &title,
            body: "Working body retained during archive",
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
    // A real, exact saved-edition witness; the preview cannot touch the pin
    // or make a reader's identity part of the author's review.
    let version: i64 =
        sqlx::query_scalar("SELECT version_id FROM chapter_publications WHERE chapter_id=$1")
            .bind(published)
            .fetch_one(&pool)
            .await
            .unwrap();
    sqlx::query(
        "INSERT INTO reader_saved_free_chapters(user_id,chapter_id,version_id) VALUES($1,$2,$3)",
    )
    .bind(other)
    .bind(published)
    .bind(version)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        repo.preview_published_chapter_withdrawal(owner, &other_digest, book, &[1])
            .await,
        Err(AuthorError::Forbidden)
    );
    assert_eq!(
        repo.preview_published_chapter_withdrawal(other, &other_digest, book, &[1])
            .await,
        Err(AuthorError::Missing)
    );
    assert_eq!(
        repo.preview_published_chapter_withdrawal(owner, &digest, book, &[1, 2])
            .await,
        Err(AuthorError::Conflict)
    );
    let impact = repo
        .preview_published_chapter_withdrawal(owner, &digest, book, &[1])
        .await
        .unwrap();
    assert_eq!(impact.book_id, book);
    assert_eq!(impact.chapters.len(), 1);
    let exact = &impact.chapters[0];
    assert_eq!(
        (exact.chapter_id, exact.published_version_id),
        (published, version)
    );
    assert!(exact.has_saved_free_pin);
    assert!(!exact.has_purchase_history);
    let unchanged: (i64, i64, bool, bool) = sqlx::query_as(
        "SELECT p.version_id,r.version_id,c.is_deleted,c.admin_hold
         FROM chapters c JOIN chapter_publications p ON p.chapter_id=c.id
         JOIN reader_saved_free_chapters r ON r.chapter_id=c.id AND r.user_id=$2
         WHERE c.id=$1",
    )
    .bind(published)
    .bind(other)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(unchanged, (version, version, false, false));
    println!("BOOK_07_PUBLISHED_PREVIEW_IS_EXACT_AND_READ_ONLY_OK");
    let original: Vec<(i64, i32, i64, i64)> = sqlx::query_as(
        "SELECT c.id,c.chapter_no,d.version_id,
                COALESCE(c.display_order_key,c.chapter_no::bigint*4294967296)
         FROM chapters c JOIN chapter_working_drafts d ON c.id=d.chapter_id
         WHERE c.book_id=$1 AND c.id=ANY($2) ORDER BY c.id",
    )
    .bind(book)
    .bind(&ids[..])
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        repo.preview_bulk_draft_archive(other, book, &[2, 3], Archive)
            .await,
        Err(AuthorError::Missing)
    );
    assert_eq!(
        repo.preview_bulk_draft_archive(owner, book, &[1, 2], Archive)
            .await,
        Err(AuthorError::Conflict)
    );
    let plan = repo
        .preview_bulk_draft_archive(owner, book, &[2, 3], Archive)
        .await
        .unwrap();
    assert_eq!(
        repo.apply_bulk_draft_archive(owner, &other_digest, plan.clone())
            .await,
        Err(AuthorError::Forbidden)
    );
    let mut stale = plan.clone();
    stale.chapters[1].edit_revision += 1;
    assert_eq!(
        repo.apply_bulk_draft_archive(owner, &digest, stale).await,
        Err(AuthorError::Conflict)
    );
    assert!(repo
        .list_archived_author_drafts(owner, book, 0)
        .await
        .unwrap()
        .is_empty());
    assert_eq!(
        repo.apply_bulk_draft_archive(owner, &digest, plan.clone())
            .await,
        Ok(2)
    );
    assert_eq!(
        repo.apply_bulk_draft_archive(owner, &digest, plan.clone())
            .await,
        Err(AuthorError::Conflict)
    );
    let visible = repo.list_owned_chapters(owner, book).await.unwrap();
    assert_eq!(visible.len(), 1);
    let archived = repo
        .list_archived_author_drafts(owner, book, 0)
        .await
        .unwrap();
    assert_eq!(
        archived
            .iter()
            .map(|row| row.chapter_no)
            .collect::<Vec<_>>(),
        vec![2, 3]
    );
    assert_eq!(
        repo.list_archived_author_drafts(owner, book, 2)
            .await
            .unwrap()
            .len(),
        1
    );
    for row in &plan.chapters {
        assert!(repo
            .pending_free_chapter(owner, book, row.chapter_id)
            .await
            .unwrap()
            .is_none());
        assert_eq!(
            repo.release_pending_free_chapter(
                owner,
                book,
                row.chapter_id,
                row.edit_revision + 1,
                row.version_id,
            )
            .await,
            Err(AuthorError::Missing)
        );
        let logical_version_retained: bool = sqlx::query_scalar(
            "SELECT is_logically_retained FROM d001_chapter_materialization_roles
             WHERE chapter_id=$1 AND version_id=$2",
        )
        .bind(row.chapter_id)
        .bind(row.version_id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert!(logical_version_retained);
    }
    let current_order_rev: i64 =
        sqlx::query_scalar("SELECT chapter_display_order_revision FROM books WHERE id=$1")
            .bind(book)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(current_order_rev, 1);
    let restore = repo
        .preview_bulk_draft_archive(owner, book, &[2, 3], Restore)
        .await
        .unwrap();
    let (a, b) = tokio::join!(
        repo.apply_bulk_draft_archive(owner, &digest, restore.clone()),
        repo.apply_bulk_draft_archive(owner, &digest, restore),
    );
    assert!(matches!(
        (a, b),
        (Ok(2), Err(AuthorError::Conflict)) | (Err(AuthorError::Conflict), Ok(2))
    ));
    let after: Vec<(i64, i32, i64, i64)> = sqlx::query_as(
        "SELECT c.id,c.chapter_no,d.version_id,
                COALESCE(c.display_order_key,c.chapter_no::bigint*4294967296)
         FROM chapters c JOIN chapter_working_drafts d ON c.id=d.chapter_id
         WHERE c.book_id=$1 AND c.id=ANY($2) ORDER BY c.id",
    )
    .bind(book)
    .bind(&ids[..])
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(after, original);
    let publication_count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM chapter_publications p
         JOIN chapters c ON c.id=p.chapter_id WHERE c.book_id=$1",
    )
    .bind(book)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(publication_count, 1);
    assert!(!ids.contains(&published));
}
