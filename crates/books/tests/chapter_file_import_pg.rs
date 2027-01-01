//! H-09/S023: real PostgreSQL all-or-nothing owner-only chapter import.
#[path = "authoring_pg/slot_fixture.rs"]
mod slot_fixture;

use sha2::{Digest, Sha256};
use sqlx::PgPool;
use std::time::{SystemTime, UNIX_EPOCH};
use tor_books::{
    repositories::{
        free_s3_publish::{PgFreeS3Publication, VerifiedFreeImportEdition},
        postgres::PgAuthoring,
    },
    services::{
        authoring::{new_book, save_chapter, AuthorError, SaveChapterRequest},
        chapter_file_import::{parse_text, ImportedChapter},
    },
};

#[tokio::test]
#[ignore = "requires disposable PostgreSQL 18 /tor_ci"]
async fn h_09_batch_import_is_atomic_private_and_idempotent() {
    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL");
    assert!(url.ends_with("/tor_ci"), "no production database");
    let pool = PgPool::connect(&url).await.expect("PG connect");
    let repo = PgAuthoring::new(pool.clone());
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let actor: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash,can_create_books)
         VALUES($1,'Importer','$argon2id$test',true) RETURNING id",
    )
    .bind(format!("h09-{nonce}@tor-ci.example"))
    .fetch_one(&pool)
    .await
    .unwrap();
    let stranger: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash)
         VALUES($1,'Not importer','$argon2id$test') RETURNING id",
    )
    .bind(format!("h09-other-{nonce}@tor-ci.example"))
    .fetch_one(&pool)
    .await
    .unwrap();
    let book = new_book(
        &format!("tor-ci:h09:{nonce}"),
        "ru",
        "Сборник глав",
        &"b".repeat(43),
    )
    .unwrap();
    let book_id = repo.create_owned_book(actor, &book).await.unwrap();
    let chapters = parse_text(
        "chapters.txt",
        "# Глава 1: Начало\r\nПервый абзац\r\nГлава 2 — Вторая\r\nВторой абзац",
    )
    .unwrap();
    let key = "c".repeat(43);
    assert_eq!(
        repo.import_draft_chapter_batch(stranger, book_id, &key, &chapters)
            .await,
        Err(AuthorError::Missing),
    );
    assert_eq!(
        repo.import_draft_chapter_batch(actor, book_id, &key, &chapters)
            .await,
        Ok(2)
    );
    assert_eq!(
        repo.import_draft_chapter_batch(actor, book_id, &key, &chapters)
            .await,
        Ok(2),
        "same command replays without duplicating any chapter/version"
    );
    let changed = parse_text("chapters.txt", "Глава 1: Другое\nТекст").unwrap();
    assert_eq!(
        repo.import_draft_chapter_batch(actor, book_id, &key, &changed)
            .await,
        Err(AuthorError::Conflict),
        "same key but different content must not replay"
    );
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM chapters WHERE book_id=$1")
        .bind(book_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(count, 2);
    let versions: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM chapter_versions v
         JOIN chapters c ON c.id=v.chapter_id WHERE c.book_id=$1",
    )
    .bind(book_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(versions, 2);
    let releases: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM chapter_first_release_events e
         JOIN chapters c ON c.id=e.chapter_id WHERE c.book_id=$1",
    )
    .bind(book_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(releases, 0, "import is not a publication");
    let saved_body: String = sqlx::query_scalar(
        "SELECT v.body_markdown FROM chapters c
         JOIN chapter_publications p ON p.chapter_id=c.id
         JOIN chapter_versions v ON v.id=p.version_id
         WHERE c.book_id=$1 AND c.chapter_no=1",
    )
    .bind(book_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(saved_body, "Первый абзац");
    let visible: String = sqlx::query_scalar("SELECT visibility FROM books WHERE id=$1")
        .bind(book_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(visible, "draft");

    // First valid chapter of this new batch would insert; second conflicts.
    // PostgreSQL must roll back BOTH the new chapter and batch command.
    let with_conflict = parse_text(
        "more.md",
        "Глава 3: Новая\nТекст третьей\nГлава 1: Уже занята\nТекст повтора",
    )
    .unwrap();
    let bad_key = "d".repeat(43);
    assert_eq!(
        repo.import_draft_chapter_batch(actor, book_id, &bad_key, &with_conflict)
            .await,
        Err(AuthorError::Conflict),
    );
    let unchanged: i64 = sqlx::query_scalar("SELECT count(*) FROM chapters WHERE book_id=$1")
        .bind(book_id)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(unchanged, 2, "no half-import");
    let failed_batch: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM chapter_import_batches WHERE user_id=$1 AND command_key=$2",
    )
    .bind(actor)
    .bind(&bad_key)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(failed_batch, 0, "the failed command never commits");

    slot_fixture::approve_book(&pool, book_id).await;
    let activated: Vec<(i32, bool, i64, i64)> = sqlx::query_as(
        "SELECT c.chapter_no,e.version_id=p.version_id,e.creator_user_id,
                (SELECT count(*) FROM outbox_events o
                 WHERE o.dedupe_key='chapter-published:' || c.id || ':' || p.version_id)
         FROM chapters c JOIN chapter_publications p ON p.chapter_id=c.id
         JOIN chapter_first_release_events e ON e.chapter_id=c.id
         WHERE c.book_id=$1 ORDER BY c.chapter_no",
    )
    .bind(book_id)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(activated, [(1, true, actor, 1), (2, true, actor, 1)]);
    assert_eq!(
        repo.import_draft_chapter_batch(actor, book_id, &key, &chapters)
            .await,
        Ok(2),
        "replaying a completed private import after approval cannot create new releases"
    );
    let future = parse_text(
        "more.txt",
        "Глава 3: Новая\nТекст\nГлава 5: Ещё одна\nПродолжение",
    )
    .unwrap();
    let future_key = "e".repeat(43);
    for _ in 0..2 {
        assert_eq!(
            repo.append_public_chapter_batch(actor, book_id, &future_key, &future)
                .await,
            Ok(2)
        );
    }
    let editions: Vec<(i64, i32, bool)> = sqlx::query_as(
        "SELECT c.id,c.chapter_no,p.version_id IS NOT NULL
         FROM chapters c LEFT JOIN chapter_publications p ON p.chapter_id=c.id
         WHERE c.book_id=$1 ORDER BY c.chapter_no",
    )
    .bind(book_id)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        editions
            .iter()
            .map(|&(_, number, live)| (number, live))
            .collect::<Vec<_>>(),
        [(1, true), (2, true), (3, false), (5, false)]
    );
    let gap = parse_text("gap.txt", "Глава 4: В середине\nТекст").unwrap();
    assert_eq!(
        repo.append_public_chapter_batch(actor, book_id, &"f".repeat(43), &gap)
            .await,
        Err(AuthorError::Conflict)
    );

    let chapter = editions[2].0;
    let pending = repo
        .pending_free_chapter(actor, book_id, chapter)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(pending.body, "Текст");
    repo.release_pending_free_chapter(
        actor,
        book_id,
        chapter,
        pending.revision,
        pending.version_id,
    )
    .await
    .unwrap();
    let releases: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM chapter_first_release_events WHERE chapter_id=$1 AND version_id=$2",
    )
    .bind(chapter)
    .bind(pending.version_id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(releases, 1);

    // At the repository boundary, use a verified SINGLE receipt fixture.
    // Its bytes never enter PostgreSQL and it uses the same release command.
    let s3 = PgFreeS3Publication::new(pool.clone());
    let bucket = "tor-ci-s023-import";
    let key = "g".repeat(43);
    let chapters = parse_text("single.txt", "Глава 6: Из хранилища\nЗакрытый текст").unwrap();
    let ids = s3
        .prepare_public_append(actor, book_id, &key, &chapters)
        .await
        .unwrap();
    let edition = VerifiedFreeImportEdition {
        chapter_id: ids[0].chapter_id,
        version_id: ids[0].version_id,
        sha256: Sha256::digest(chapters[0].body.as_bytes()).into(),
        size_bytes: chapters[0].body.len() as u64,
    };
    s3.mark_import_verified(actor, &key, bucket, &edition)
        .await
        .unwrap();
    let (chapter, version) = (edition.chapter_id, edition.version_id);
    let editions = [edition];
    for _ in 0..2 {
        assert_eq!(
            s3.finish_public_append(actor, book_id, &key, &chapters, bucket, &editions)
                .await,
            Ok(1)
        );
    }
    let draft: (bool, bool) = sqlx::query_as(
        "SELECT v.body_markdown IS NULL,p.version_id IS NULL
         FROM chapter_working_drafts d JOIN chapter_versions v ON v.id=d.version_id
         LEFT JOIN chapter_publications p ON p.chapter_id=d.chapter_id
         WHERE d.chapter_id=$1 AND d.version_id=$2",
    )
    .bind(chapter)
    .bind(version)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(draft, (true, true));
    repo.release_pending_free_chapter(actor, book_id, chapter, 1, version)
        .await
        .unwrap();
    assert!(repo
        .pending_free_chapter(actor, book_id, chapter)
        .await
        .unwrap()
        .is_none());

    // The old delayed approval must never replay as an immediate append.
    assert_eq!(
        repo.publish_imported_chapter_batch(actor, book_id, &future_key, &future)
            .await,
        Err(AuthorError::Conflict)
    );
    let immediate = parse_text("now.txt", "Глава 7: Сейчас\nОткрытый текст").unwrap();
    let now_key = "h".repeat(43);
    for _ in 0..2 {
        assert_eq!(
            repo.publish_imported_chapter_batch(actor, book_id, &now_key, &immediate)
                .await,
            Ok(1)
        );
    }

    let sources = parse_text("now-s3.txt", "Глава 8: Сейчас S3\nТекст в S3").unwrap();
    let key = "i".repeat(43);
    let reserved = s3
        .prepare_import_mode(
            actor,
            book_id,
            &key,
            &sources,
            tor_books::services::chapter_file_import::ChapterImportMode::ImmediateAppend,
        )
        .await
        .unwrap();
    let editions = [VerifiedFreeImportEdition {
        chapter_id: reserved[0].chapter_id,
        version_id: reserved[0].version_id,
        sha256: Sha256::digest(sources[0].body.as_bytes()).into(),
        size_bytes: sources[0].body.len() as u64,
    }];
    assert_eq!(
        s3.finish_immediate_append(actor, book_id, &key, &sources, bucket, &editions)
            .await,
        Err(AuthorError::Conflict)
    );
    s3.mark_import_verified(actor, &key, bucket, &editions[0])
        .await
        .unwrap();
    assert_eq!(
        s3.finish_public_append(actor, book_id, &key, &sources, bucket, &editions)
            .await,
        Err(AuthorError::Conflict)
    );
    for _ in 0..2 {
        assert_eq!(
            s3.finish_immediate_append(actor, book_id, &key, &sources, bucket, &editions)
                .await,
            Ok(1)
        );
    }
    let states: Vec<(i32, bool, i64, i64)> = sqlx::query_as(
        "SELECT c.chapter_no,p.version_id IS NOT NULL,
                (SELECT count(*) FROM chapter_first_release_events e WHERE e.chapter_id=c.id),
                (SELECT count(*) FROM outbox_events o WHERE o.event_type='ChapterPublished'
                    AND o.aggregate_kind='chapter' AND o.aggregate_id=c.id)
         FROM chapters c LEFT JOIN chapter_publications p ON p.chapter_id=c.id
         WHERE c.book_id=$1 AND c.chapter_no IN (5,7,8) ORDER BY c.chapter_no",
    )
    .bind(book_id)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(states, [(5, false, 0, 0), (7, true, 1, 1), (8, true, 1, 1)]);
    let bodyless: bool =
        sqlx::query_scalar("SELECT body_markdown IS NULL FROM chapter_versions WHERE id=$1")
            .bind(editions[0].version_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(bodyless);
    pool.close().await;
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL 18 /tor_ci"]
async fn h_09_verified_s3_registration_import_opens_exact_editions_on_approval() {
    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL");
    assert!(url.ends_with("/tor_ci"), "no production database");
    let pool = PgPool::connect(&url).await.unwrap();
    let repo = PgAuthoring::new(pool.clone());
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let owner: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash,can_create_books)
         VALUES($1,'S3 registration importer','$argon2id$test',true) RETURNING id",
    )
    .bind(format!("h09-s3-registration-{nonce}@tor-ci.example"))
    .fetch_one(&pool)
    .await
    .unwrap();
    let request = new_book(
        &format!("ci:h09:s3-registration:{nonce}"),
        "ru",
        &format!("S3 registration import {nonce}"),
        &"a".repeat(43),
    )
    .unwrap();
    let book = repo.create_owned_book(owner, &request).await.unwrap();
    let s3 = PgFreeS3Publication::new(pool.clone());
    let bucket = "tor-ci-s023-import";
    let key = "b".repeat(43);
    let chapters = parse_text("batch.txt", "Глава 1: Подготовлена\nЗакрытый текст").unwrap();
    let ids = s3
        .prepare_import(owner, book, &key, &chapters)
        .await
        .unwrap();
    let editions = [VerifiedFreeImportEdition {
        chapter_id: ids[0].chapter_id,
        version_id: ids[0].version_id,
        sha256: Sha256::digest(chapters[0].body.as_bytes()).into(),
        size_bytes: chapters[0].body.len() as u64,
    }];
    s3.mark_import_verified(owner, &key, bucket, &editions[0])
        .await
        .unwrap();
    assert_eq!(
        s3.finish_import(owner, book, &key, &chapters, bucket, &editions)
            .await,
        Ok(1)
    );
    let chapter = editions[0].chapter_id;
    let version = editions[0].version_id;
    let proof_sql = "SELECT b.visibility,c.visibility,p.version_id,v.body_markdown IS NULL,
                (SELECT count(*) FROM chapter_first_release_events f
                 WHERE f.chapter_id=c.id AND f.version_id=p.version_id),
                (SELECT count(*) FROM outbox_events o
                 WHERE o.dedupe_key='chapter-published:' || c.id || ':' || p.version_id)
         FROM books b JOIN chapters c ON c.book_id=b.id
         JOIN chapter_publications p ON p.chapter_id=c.id
         JOIN chapter_versions v ON v.id=p.version_id
         WHERE b.id=$1 AND c.id=$2";
    let before: (String, String, i64, bool, i64, i64) = sqlx::query_as(proof_sql)
        .bind(book)
        .bind(chapter)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        before,
        ("draft".into(), "public".into(), version, true, 0, 0)
    );
    slot_fixture::approve_book(&pool, book).await;
    let after: (String, String, i64, bool, i64, i64) = sqlx::query_as(proof_sql)
        .bind(book)
        .bind(chapter)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        after,
        ("public".into(), "public".into(), version, true, 1, 1)
    );
    assert_eq!(
        s3.finish_import(owner, book, &key, &chapters, bucket, &editions)
            .await,
        Ok(1)
    );
    let replay: (String, String, i64, bool, i64, i64) = sqlx::query_as(proof_sql)
        .bind(book)
        .bind(chapter)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(replay, after);
    pool.close().await;
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL 18 /tor_ci"]
async fn s023_append_racing_manual_save_commits_the_entire_winning_command() {
    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL");
    assert!(url.ends_with("/tor_ci"), "no production database");
    let pool = PgPool::connect(&url).await.unwrap();
    let repo = PgAuthoring::new(pool.clone());
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let actor: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash,can_create_books)
         VALUES($1,'Append race owner','$argon2id$test',true) RETURNING id",
    )
    .bind(format!("s023-append-race-{nonce}@example.test"))
    .fetch_one(&pool)
    .await
    .unwrap();
    let draft = new_book(
        &format!("ci:s023:append-race:{nonce}"),
        "ru",
        &format!("Проверка продолжения {nonce}"),
        &"a".repeat(43),
    )
    .unwrap();
    let book = repo.create_owned_book(actor, &draft).await.unwrap();
    let chapter = |number| ImportedChapter {
        number,
        title: format!("Глава {number}"),
        body: format!("Текст главы {number}"),
    };
    let original = (1..=300).map(chapter).collect::<Vec<_>>();
    assert_eq!(
        repo.import_draft_chapter_batch(actor, book, &"b".repeat(43), &original)
            .await,
        Ok(300)
    );
    slot_fixture::approve_book(&pool, book).await;
    let continuation = (301..=320).map(chapter).collect::<Vec<_>>();
    let import_key = "c".repeat(43);
    let manual = save_chapter(SaveChapterRequest {
        book_id: book as u64,
        chapter_id: None,
        number: 301,
        expected_revision: 0,
        title: "Ручная глава",
        body: "Ручной текст",
        access: "free",
        price_amount: 0,
        command_key: &"d".repeat(43),
    })
    .unwrap();

    let (import, save) = tokio::join!(
        repo.append_public_chapter_batch(actor, book, &import_key, &continuation),
        repo.create_pending_free_chapter(actor, &manual),
    );
    let expected = match (import, save) {
        (Ok(20), Err(AuthorError::Conflict)) => continuation
            .iter()
            .map(|chapter| (chapter.number, chapter.title.clone(), chapter.body.clone()))
            .collect::<Vec<_>>(),
        (Err(AuthorError::Conflict), Ok(_)) => vec![(301, manual.title, manual.body)],
        outcomes => panic!("expected exactly one successful writer, got {outcomes:?}"),
    };
    let retry = repo
        .append_public_chapter_batch(actor, book, &import_key, &continuation)
        .await;
    if expected.len() == 20 {
        assert_eq!(retry, Ok(20));
    } else {
        assert_eq!(retry, Err(AuthorError::Conflict));
    }

    let actual: Vec<(i32, String, String)> = sqlx::query_as(
        "SELECT c.chapter_no,c.title,v.body_markdown FROM chapters c
         JOIN chapter_working_drafts d ON d.chapter_id=c.id
         JOIN chapter_versions v ON v.id=d.version_id
         WHERE c.book_id=$1 AND c.chapter_no>300 ORDER BY c.chapter_no",
    )
    .bind(book)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(actual, expected);
    let published: Vec<(i32, String, String)> = sqlx::query_as(
        "SELECT c.chapter_no,c.title,v.body_markdown FROM chapters c
         JOIN chapter_publications p ON p.chapter_id=c.id
         JOIN chapter_versions v ON v.id=p.version_id
         WHERE c.book_id=$1 ORDER BY c.chapter_no",
    )
    .bind(book)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        published,
        original
            .into_iter()
            .map(|chapter| (chapter.number, chapter.title, chapter.body))
            .collect::<Vec<_>>()
    );
    pool.close().await;
}
