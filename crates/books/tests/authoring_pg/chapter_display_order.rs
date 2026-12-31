#[path = "chapter_display_order/bulk_archive.rs"]
mod bulk_archive;
#[path = "chapter_display_order/bulk_publish.rs"]
mod bulk_publish;
#[path = "chapter_display_order/bulk_schedule_change.rs"]
mod bulk_schedule_change;
#[path = "slot_fixture.rs"]
mod slot_fixture;

use super::user_session;
use sqlx::PgPool;
use tor_books::{
    repositories::postgres::{
        ChapterDisplayGroupCommand, ChapterDisplayMove, ChapterGroupNumberSelection,
        DueReleaseOutcome, PgAuthoring,
    },
    services::authoring::{new_book, save_chapter, AuthorError, SaveChapterRequest},
};

async fn add(repo: &PgAuthoring, actor: i64, book: i64, number: i32, key: char) -> i64 {
    let title = format!("Chapter {number}");
    let command_key: String = std::iter::repeat_n(key, 43).collect();
    let request = save_chapter(SaveChapterRequest {
        book_id: book as u64,
        chapter_id: None,
        number,
        expected_revision: 0,
        title: &title,
        body: "Original text and original source",
        access: "free",
        price_amount: 0,
        command_key: &command_key,
    })
    .unwrap();
    repo.create_free_chapter(actor, &request)
        .await
        .unwrap()
        .chapter_id
}

async fn exact_content(pool: &PgPool, book: i64) -> (Vec<String>, Vec<String>) {
    let chapters = sqlx::query_scalar(
        "SELECT (to_jsonb(c)-'display_order_key')::text
         FROM chapters c WHERE c.book_id=$1 ORDER BY c.id",
    )
    .bind(book)
    .fetch_all(pool)
    .await
    .unwrap();
    let versions = sqlx::query_scalar(
        "SELECT to_jsonb(v)::text FROM chapter_versions v
         JOIN chapters c ON c.id=v.chapter_id
         WHERE c.book_id=$1 ORDER BY v.id",
    )
    .bind(book)
    .fetch_all(pool)
    .await
    .unwrap();
    (chapters, versions)
}

async fn ordered(pool: &PgPool, book: i64) -> Vec<i32> {
    sqlx::query_scalar(
        "SELECT chapter_no FROM chapters WHERE book_id=$1
         ORDER BY COALESCE(display_order_key, chapter_no::BIGINT * 4294967296),id",
    )
    .bind(book)
    .fetch_all(pool)
    .await
    .unwrap()
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn b12_display_move_is_owner_bound_atomic_and_preserves_canonical_rows() {
    let url = std::env::var("TEST_DATABASE_URL").expect("PG CI URL");
    assert!(url.ends_with("/tor_ci") && url.contains("127.0.0.1:5432"));
    let pool = PgPool::connect(&url).await.unwrap();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let (owner, digest) = user_session(&pool, "order-owner", stamp).await;
    let (other, other_digest) = user_session(&pool, "order-other", stamp).await;
    let repo = PgAuthoring::new(pool.clone());
    let request = new_book(
        &format!("enot-order:{stamp}"),
        "ru",
        &format!("ENOT display order {stamp}"),
        &"o".repeat(43),
    )
    .unwrap();
    let book = repo.create_owned_book(owner, &request).await.unwrap();
    sqlx::query("INSERT INTO book_members(book_id,user_id,role) VALUES($1,$2,'translator')")
        .bind(book)
        .bind(other)
        .execute(&pool)
        .await
        .unwrap();
    let one = add(&repo, owner, book, 1, 'a').await;
    add(&repo, owner, book, 4, 'b').await;
    let eight = add(&repo, owner, book, 8, 'c').await;
    let saved = exact_content(&pool, book).await;
    assert!(!saved.1.is_empty());
    assert_eq!(ordered(&pool, book).await, [1, 4, 8]);

    let selection = ChapterDisplayMove {
        chapter_id: eight,
        before_chapter_id: Some(one),
    };
    assert_eq!(
        repo.preview_owned_chapter_display_move(other, book, selection)
            .await,
        Err(AuthorError::Missing)
    );
    let preview = repo
        .preview_owned_chapter_display_move(owner, book, selection)
        .await
        .unwrap();
    assert_eq!(preview.revision, 0);
    assert_eq!(
        repo.apply_owned_chapter_display_move(owner, &other_digest, preview)
            .await,
        Err(AuthorError::Forbidden)
    );
    assert_eq!(
        repo.apply_owned_chapter_display_move(other, &other_digest, preview)
            .await,
        Err(AuthorError::Missing)
    );
    let (left, right) = tokio::join!(
        repo.apply_owned_chapter_display_move(owner, &digest, preview),
        repo.apply_owned_chapter_display_move(owner, &digest, preview),
    );
    assert!(matches!(
        (left, right),
        (Ok(1), Err(AuthorError::Conflict)) | (Err(AuthorError::Conflict), Ok(1))
    ));
    assert_eq!(ordered(&pool, book).await, [8, 1, 4]);
    assert_eq!(exact_content(&pool, book).await, saved);

    let noop = repo
        .preview_owned_chapter_display_move(owner, book, selection)
        .await
        .unwrap();
    assert_eq!(noop.current_key, noop.next_key);
    assert_eq!(
        repo.apply_owned_chapter_display_move(owner, &digest, noop)
            .await,
        Ok(1)
    );
    let audit: Vec<(i64, i64, i64, i64)> = sqlx::query_as(
        "SELECT revision,chapter_id,old_key,new_key
         FROM book_chapter_display_order_audit WHERE book_id=$1 ORDER BY revision",
    )
    .bind(book)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(audit, [(1, eight, preview.current_key, preview.next_key)]);

    assert_eq!(
        repo.next_owned_chapter_number(owner, book).await.unwrap(),
        9
    );
    add(&repo, owner, book, 9, 'd').await;
    assert_eq!(ordered(&pool, book).await, [8, 1, 4, 9]);
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn b12_order_keyset_has_an_index_range_on_a_100k_chapter_book() {
    let url = std::env::var("TEST_DATABASE_URL").expect("PG CI URL");
    assert!(url.ends_with("/tor_ci") && url.contains("127.0.0.1:5432"));
    let pool = PgPool::connect(&url).await.unwrap();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let (owner, _) = user_session(&pool, "order-scale-owner", stamp).await;
    let repo = PgAuthoring::new(pool.clone());
    let request = new_book(
        &format!("enot-order-scale:{stamp}"),
        "ru",
        &format!("ENOT order scale {stamp}"),
        &"z".repeat(43),
    )
    .unwrap();
    let book = repo.create_owned_book(owner, &request).await.unwrap();
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL statement_timeout = '30s'")
        .execute(&mut *tx)
        .await
        .unwrap();

    // Earlier isolated CI cases reserve explicit chapter IDs above the sequence.
    let id_base: i64 = sqlx::query_scalar("SELECT COALESCE(max(id),0)+1000000 FROM chapters")
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    for (first, last) in [(1_i32, 500_i32), (501, 100_000)] {
        let inserted = sqlx::query(
            "INSERT INTO chapters (id,book_id,chapter_no,title,visibility,access_level,price_amount)
             SELECT $4::BIGINT+n,$1,n,'TOC scale fixture','draft','free',0
             FROM generate_series($2::int,$3::int) n",
        )
        .bind(book)
        .bind(first)
        .bind(last)
        .bind(id_base)
        .execute(&mut *tx)
        .await
        .unwrap();
        assert_eq!(inserted.rows_affected(), (last - first + 1) as u64);
        let edge = (i64::from(last) / 2) * 4_294_967_296;
        let page: Vec<i32> = sqlx::query_scalar(
            "SELECT chapter_no FROM chapters
             WHERE book_id=$1 AND COALESCE(display_order_key,chapter_no::BIGINT * 4294967296)>$2
             ORDER BY COALESCE(display_order_key,chapter_no::BIGINT * 4294967296) LIMIT 51",
        )
        .bind(book)
        .bind(edge)
        .fetch_all(&mut *tx)
        .await
        .unwrap();
        let expected: Vec<i32> = ((last / 2 + 1)..=(last / 2 + 51)).collect();
        assert_eq!(page, expected);

        if last == 100_000 {
            let plan: Vec<String> = sqlx::query_scalar(
                "EXPLAIN (ANALYZE, COSTS OFF, TIMING OFF, SUMMARY OFF)
                 SELECT chapter_no FROM chapters WHERE book_id=$1
                   AND COALESCE(display_order_key,chapter_no::BIGINT * 4294967296)>$2
                 ORDER BY COALESCE(display_order_key,chapter_no::BIGINT * 4294967296) LIMIT 51",
            )
            .bind(book)
            .bind(edge)
            .fetch_all(&mut *tx)
            .await
            .unwrap();
            let plan = plan.join("\n");
            assert!(
                plan.contains("using chapters_book_display_order_key"),
                "{plan}"
            );
            assert!(
                plan.lines().any(|line| line.contains("Index Cond:")
                    && line.contains("book_id")
                    && line.contains("COALESCE")),
                "{plan}"
            );
            assert!(
                !plan.contains("Sort") && !plan.contains("Seq Scan"),
                "{plan}"
            );
        }
    }
    tx.rollback().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn b12_group_move_and_latest_undo_are_atomic_and_keep_exact_editions() {
    let url = std::env::var("TEST_DATABASE_URL").expect("PG CI URL");
    assert!(url.ends_with("/tor_ci") && url.contains("127.0.0.1:5432"));
    let pool = PgPool::connect(&url).await.unwrap();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let (owner, digest) = user_session(&pool, "order-group-owner", stamp).await;
    let (other, other_digest) = user_session(&pool, "order-group-other", stamp).await;
    let repo = PgAuthoring::new(pool.clone());
    let request = new_book(
        &format!("enot-order-group:{stamp}"),
        "ru",
        &format!("ENOT grouped order {stamp}"),
        &"g".repeat(43),
    )
    .unwrap();
    let book = repo.create_owned_book(owner, &request).await.unwrap();
    let one = add(&repo, owner, book, 1, 'a').await;
    let four = add(&repo, owner, book, 4, 'b').await;
    let eight = add(&repo, owner, book, 8, 'c').await;
    add(&repo, owner, book, 9, 'd').await;
    let original = exact_content(&pool, book).await;
    let move_group = ChapterDisplayGroupCommand::Move {
        chapter_ids: vec![eight, four],
        before_chapter_id: Some(one),
    };
    assert_eq!(
        repo.preview_owned_chapter_display_group(other, book, move_group.clone())
            .await,
        Err(AuthorError::Missing)
    );
    let preview = repo
        .preview_owned_chapter_display_group(owner, book, move_group.clone())
        .await
        .unwrap();
    assert_eq!(preview.changes[0].chapter_id, four);
    assert_eq!(preview.changes[1].chapter_id, eight);
    let numbered = repo
        .preview_owned_chapter_display_group_by_number(
            owner,
            book,
            ChapterGroupNumberSelection::Range { first: 4, last: 8 },
            Some(1),
        )
        .await
        .unwrap();
    assert_eq!(numbered.plan.changes, preview.changes);
    assert_eq!(
        numbered
            .rows
            .iter()
            .map(|row| row.number)
            .collect::<Vec<_>>(),
        [4, 8]
    );
    assert!(numbered
        .rows
        .iter()
        .all(|row| row.next_before.is_none() && row.next_after == Some(1)));
    assert!(numbered
        .rows
        .iter()
        .all(|row| row.previous_before == Some(1) && row.previous_after == Some(9)));
    assert!(matches!(
        repo.preview_owned_chapter_display_group_by_number(
            owner,
            book,
            ChapterGroupNumberSelection::Explicit(vec![4, 5]),
            Some(1),
        )
        .await,
        Err(AuthorError::Missing)
    ));
    assert_eq!(
        repo.apply_owned_chapter_display_group(owner, &other_digest, preview.clone())
            .await,
        Err(AuthorError::Forbidden)
    );
    let (a, b) = tokio::join!(
        repo.apply_owned_chapter_display_group(owner, &digest, preview.clone()),
        repo.apply_owned_chapter_display_group(owner, &digest, preview)
    );
    assert!(matches!(
        (a, b),
        (Ok(1), Err(AuthorError::Conflict)) | (Err(AuthorError::Conflict), Ok(1))
    ));
    assert_eq!(ordered(&pool, book).await, [4, 8, 1, 9]);
    let noop = repo
        .preview_owned_chapter_display_group(owner, book, move_group)
        .await
        .unwrap();
    assert_eq!(
        repo.apply_owned_chapter_display_group(owner, &digest, noop)
            .await,
        Ok(1)
    );
    let undo = repo
        .preview_owned_chapter_display_group(owner, book, ChapterDisplayGroupCommand::UndoLatest)
        .await
        .unwrap();
    assert_eq!(undo.changes.len(), 2);
    assert_eq!(
        repo.apply_owned_chapter_display_group(owner, &digest, undo.clone())
            .await,
        Ok(2)
    );
    assert_eq!(ordered(&pool, book).await, [1, 4, 8, 9]);
    assert_eq!(exact_content(&pool, book).await, original);
    assert_eq!(
        repo.apply_owned_chapter_display_group(owner, &digest, undo)
            .await,
        Err(AuthorError::Conflict)
    );
    assert_eq!(
        repo.preview_owned_chapter_display_group(
            owner,
            book,
            ChapterDisplayGroupCommand::UndoLatest
        )
        .await,
        Err(AuthorError::Conflict)
    );
    let audit: Vec<(i64, i64, Option<i64>)> = sqlx::query_as(
        "SELECT revision,count(*),min(undo_of_revision) FROM book_chapter_display_order_audit
         WHERE book_id=$1 GROUP BY revision ORDER BY revision",
    )
    .bind(book)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(audit, [(1, 2, None), (2, 2, Some(1))]);

    let to_end = ChapterDisplayGroupCommand::Move {
        chapter_ids: vec![eight, four],
        before_chapter_id: None,
    };
    let stale = repo
        .preview_owned_chapter_display_group(owner, book, to_end.clone())
        .await
        .unwrap();
    // A real author append changes the reviewed last neighbor without an order
    // revision increment. Confirmation must recompute even at the same revision.
    add(&repo, owner, book, 10, 'e').await;
    let read_positions = || {
        sqlx::query_as::<_, (i64, Option<i64>)>(
            "SELECT id,display_order_key FROM chapters WHERE book_id=$1 ORDER BY id",
        )
        .bind(book)
        .fetch_all(&pool)
    };
    let appended_positions = read_positions().await.unwrap();
    let appended_content = exact_content(&pool, book).await;
    let fresh = repo
        .preview_owned_chapter_display_group(owner, book, to_end)
        .await
        .unwrap();
    assert_eq!(fresh.revision, stale.revision);
    assert_ne!(fresh.changes, stale.changes);
    assert_eq!(
        repo.apply_owned_chapter_display_group(owner, &digest, stale)
            .await,
        Err(AuthorError::Conflict)
    );
    assert_eq!(read_positions().await.unwrap(), appended_positions);
    let unchanged_audit: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM book_chapter_display_order_audit WHERE book_id=$1",
    )
    .bind(book)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(unchanged_audit, 4);
    assert_eq!(
        repo.apply_owned_chapter_display_group(owner, &digest, fresh)
            .await,
        Ok(3)
    );
    assert_eq!(ordered(&pool, book).await, [1, 9, 10, 4, 8]);
    assert_eq!(exact_content(&pool, book).await, appended_content);
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL ending in /tor_ci"]
async fn b12_bulk_free_schedule_pins_reviewed_drafts_without_publishing() {
    let url = std::env::var("TEST_DATABASE_URL").expect("PG CI URL");
    assert!(url.ends_with("/tor_ci") && url.contains("127.0.0.1:5432"));
    let pool = PgPool::connect(&url).await.unwrap();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let (owner, digest) = user_session(&pool, "bulk-schedule-owner", stamp).await;
    let (other, other_digest) = user_session(&pool, "bulk-schedule-other", stamp).await;
    let repo = PgAuthoring::new(pool.clone());
    let request = new_book(
        &format!("enot-bulk-free-schedule:{stamp}"),
        "ru",
        &format!("ENOT schedule {stamp}"),
        &"s".repeat(43),
    )
    .unwrap();
    let book = repo.create_owned_book(owner, &request).await.unwrap();
    let published = add(&repo, owner, book, 1, 'a').await;
    slot_fixture::approve_book(&pool, book).await;
    let mut ids = Vec::new();
    for (number, key) in [(2, 'b'), (3, 'c')] {
        let title = format!("Scheduled fixture {number}");
        let command_key: String = std::iter::repeat_n(key, 43).collect();
        let chapter = save_chapter(SaveChapterRequest {
            book_id: book as u64,
            chapter_id: None,
            number,
            expected_revision: 0,
            title: &title,
            body: "Private until the reviewed future deadline",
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
    let deadline: i64 = sqlx::query_scalar(
        "SELECT EXTRACT(EPOCH FROM clock_timestamp()+interval '1 hour')::bigint",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(
        repo.preview_bulk_free_schedule(other, book, &ids, deadline)
            .await,
        Err(AuthorError::Missing)
    );
    assert_eq!(
        repo.preview_bulk_free_schedule(owner, book, &[published, ids[0]], deadline)
            .await,
        Err(AuthorError::Conflict)
    );
    // Initial owner release does not grant reader eligibility: the moderation
    // status of an otherwise public fixture is still pending.
    assert_eq!(
        repo.preview_bulk_free_schedule(owner, book, &ids, deadline)
            .await,
        Err(AuthorError::Conflict)
    );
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
    let preview = repo
        .preview_bulk_free_schedule(owner, book, &ids, deadline)
        .await
        .unwrap();
    assert_eq!(
        repo.apply_bulk_free_schedule(owner, &other_digest, preview.clone())
            .await,
        Err(AuthorError::Forbidden)
    );
    let mut stale = preview.clone();
    stale.chapters[1].edit_revision += 1;
    assert_eq!(
        repo.apply_bulk_free_schedule(owner, &digest, stale).await,
        Err(AuthorError::Conflict)
    );
    let schedule_count = || {
        sqlx::query_scalar::<_, i64>(
            "SELECT count(*) FROM chapter_scheduled_releases WHERE book_id=$1",
        )
        .bind(book)
        .fetch_one(&pool)
    };
    assert_eq!(schedule_count().await.unwrap(), 0);
    let unchanged = exact_content(&pool, book).await;
    let (a, b) = tokio::join!(
        repo.apply_bulk_free_schedule(owner, &digest, preview.clone()),
        repo.apply_bulk_free_schedule(owner, &digest, preview.clone())
    );
    assert!(matches!(
        (a, b),
        (Ok(2), Err(AuthorError::Conflict)) | (Err(AuthorError::Conflict), Ok(2))
    ));
    assert_eq!(schedule_count().await.unwrap(), 2);
    assert_eq!(exact_content(&pool, book).await, unchanged);
    for chapter in &preview.chapters {
        let scheduled = repo
            .scheduled_free_chapter(owner, book, chapter.chapter_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(scheduled.status, "pending");
        let pinned: (i64, i64, i64) = sqlx::query_as(
            "SELECT version_id,expected_revision,EXTRACT(EPOCH FROM scheduled_at)::bigint
             FROM chapter_scheduled_releases WHERE book_id=$1 AND chapter_id=$2",
        )
        .bind(book)
        .bind(chapter.chapter_id)
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(
            pinned,
            (chapter.version_id, chapter.edit_revision, deadline)
        );
    }
    let keep = preview.chapters[0];
    let changed = preview.chapters[1];
    let edit = save_chapter(SaveChapterRequest {
        book_id: book as u64,
        chapter_id: Some(changed.chapter_id as u64),
        number: changed.chapter_no,
        expected_revision: changed.edit_revision,
        title: "Chapter changed after the schedule was reviewed",
        body: "The newer draft must stay private",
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
    let publication = |chapter_id: i64| {
        sqlx::query_scalar::<_, i64>(
            "SELECT version_id FROM chapter_publications WHERE chapter_id=$1",
        )
        .bind(chapter_id)
        .fetch_optional(&pool)
    };
    assert_eq!(publication(keep.chapter_id).await.unwrap(), None);
    assert_eq!(publication(changed.chapter_id).await.unwrap(), None);
    // Advance only the disposable fixture's deadlines; run the real worker.
    sqlx::query(
        "UPDATE chapter_scheduled_releases SET scheduled_at=now()-interval '1 day'
         WHERE book_id=$1",
    )
    .bind(book)
    .execute(&pool)
    .await
    .unwrap();
    assert_eq!(
        repo.process_one_due_scheduled_release().await.unwrap(),
        Some((keep.chapter_id, DueReleaseOutcome::Published))
    );
    assert_eq!(
        repo.process_one_due_scheduled_release().await.unwrap(),
        Some((changed.chapter_id, DueReleaseOutcome::Stale))
    );
    let _ = repo.process_one_due_scheduled_release().await.unwrap();
    assert_eq!(
        publication(keep.chapter_id).await.unwrap(),
        Some(keep.version_id)
    );
    assert_eq!(publication(changed.chapter_id).await.unwrap(), None);
    let facts: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT chapter_id,version_id FROM chapter_first_release_events WHERE chapter_id=ANY($1)",
    )
    .bind(&ids[..])
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(facts, [(keep.chapter_id, keep.version_id)]);
}
