//! PERF-STATIC-06 / S023: large SINGLE metadata finalization on real PG18.
use super::{count, fixture, job, metadata};
use tor_books::{
    repositories::free_s3_publish::VerifiedFreeImportEdition,
    services::{
        authoring::AuthorError,
        chapter_file_import::ImportedChapter,
    },
};

#[tokio::test]
#[ignore = "requires disposable PostgreSQL18 /tor_ci"]
async fn s349_perf_static_max_batch_proofs_materialization_and_replay() {
    let (pool, actor, book, store) = fixture("perf-static-max-batch", "draft").await;
    // Deliberately exceed both the former 500-count cap and 1000 chapters.
    const TEST_CHAPTERS: usize = 1001;
    let max_chapters = i32::try_from(TEST_CHAPTERS).unwrap();
    let sources: Vec<_> = (1..=max_chapters)
        .map(|n| ImportedChapter {
            number: n,
            title: format!("Chapter {n}"),
            body: format!("Chapter {n} text."),
        })
        .collect();
    let key = "t".repeat(43);
    let pending = store
        .prepare_import(actor, book, &key, &sources)
        .await
        .unwrap();
    let editions: Vec<_> = sources
        .iter()
        .zip(pending)
        .map(|(source, reserved)| {
            let (_, sha256, size_bytes) = metadata(&source.body);
            VerifiedFreeImportEdition {
                chapter_id: reserved.chapter_id,
                version_id: reserved.version_id,
                sha256,
                size_bytes,
            }
        })
        .collect();
    let bucket = "tor-private-s349-ci";
    let last = editions.len() - 1;
    // Synthetic G receipts exercise B's real transaction and constraints.
    // These are not a claim that objects were uploaded to MinIO.
    for edition in &editions[..last] {
        store
            .mark_import_verified(actor, &key, bucket, edition)
            .await
            .unwrap();
    }
    let job_id = job(&pool, actor, book, &key, &sources, 1).await;
    assert_eq!(
        store
            .finish_import_job((job_id, 1), &sources, bucket, &editions)
            .await,
        Err(AuthorError::Conflict),
        "one missing receipt prevents the entire batch"
    );
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM chapters WHERE book_id=$1",
            book
        )
        .await,
        0
    );
    store
        .mark_import_verified(actor, &key, bucket, &editions[last])
        .await
        .unwrap();

    let mut mismatched = editions;
    mismatched.swap(0, last);
    assert_eq!(
        store
            .finish_import(actor, book, &key, &sources, bucket, &mismatched)
            .await,
        Err(AuthorError::Conflict),
        "valid receipts cannot be attached to a different source"
    );
    mismatched.swap(0, last);
    assert_eq!(
        store
            .finish_import(
                actor,
                book,
                &key,
                &sources,
                "wrong-private-bucket",
                &mismatched
            )
            .await,
        Err(AuthorError::Conflict)
    );
    let correct = mismatched[last].sha256;
    mismatched[last].sha256 = [0; 32];
    assert_eq!(
        store
            .finish_import(actor, book, &key, &sources, bucket, &mismatched)
            .await,
        Err(AuthorError::Conflict)
    );
    mismatched[last].sha256 = correct;
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM chapters WHERE book_id=$1",
            book
        )
        .await,
        0
    );
    assert_eq!(
        store
            .finish_import_job((job_id, 1), &sources, bucket, &mismatched)
            .await,
        Ok(TEST_CHAPTERS)
    );
    assert_eq!(
        store
            .finish_import(actor, book, &key, &sources, bucket, &mismatched)
            .await,
        Ok(TEST_CHAPTERS),
        "same command replays without materializing another edition"
    );
    let exact: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM free_chapter_import_reservations r
         JOIN chapters c ON c.id=r.chapter_id AND c.book_id=r.book_id
         JOIN chapter_versions v ON v.id=r.version_id AND v.chapter_id=c.id
         JOIN chapter_version_content_shapes s ON s.chapter_id=c.id AND s.version_id=v.id
         JOIN free_chapter_storage_objects f ON f.chapter_id=c.id AND f.version_id=v.id
         JOIN chapter_publications p ON p.chapter_id=c.id AND p.version_id=v.id
         WHERE r.book_id=$1 AND c.chapter_no=r.chapter_no AND c.title=r.title
           AND c.visibility='public' AND c.access_level='free' AND c.price_amount=0
           AND c.edit_revision=1 AND v.version_no=1 AND v.body_markdown IS NULL
           AND v.content_sha256=r.content_sha256 AND s.content_sha256=r.content_sha256
           AND s.block_utf16_lengths=r.block_utf16_lengths
           AND s.last_readable_block_index=r.last_readable_block_index
           AND s.last_readable_char_offset=r.last_readable_char_offset
           AND f.bucket=$2 AND f.sha256=r.content_sha256 AND f.size_bytes=r.size_bytes
           AND f.object_key='private/free-chapters/'||c.id::text||'/'||v.id::text||'.md'",
    )
    .bind(book)
    .bind(bucket)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(exact, i64::from(max_chapters));
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM chapters WHERE book_id=$1",
            book
        )
        .await,
        i64::from(max_chapters)
    );
    let status: (String, i32) =
        sqlx::query_as("SELECT status,saved_count FROM chapter_import_jobs WHERE id=$1")
            .bind(job_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(status, ("succeeded".to_owned(), max_chapters));
    let visibility: String = sqlx::query_scalar("SELECT visibility FROM books WHERE id=$1")
        .bind(book)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(visibility, "draft");
    pool.close().await;
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL18 /tor_ci"]
async fn book_01_single_public_append_remains_bodyless_and_private() {
    let (pool, actor, book, store) = fixture("public-append-single", "public").await;
    let sources = vec![
        ImportedChapter {
            number: 1,
            title: "Append A".to_owned(),
            body: "Private A".to_owned(),
        },
        ImportedChapter {
            number: 2,
            title: "Append B".to_owned(),
            body: "Private B".to_owned(),
        },
    ];
    let key = "a".repeat(43);
    let reserved = store
        .prepare_public_append(actor, book, &key, &sources)
        .await
        .unwrap();
    let editions: Vec<_> = sources
        .iter()
        .zip(reserved)
        .map(|(source, pending)| {
            let (_, sha256, size_bytes) = metadata(&source.body);
            VerifiedFreeImportEdition {
                chapter_id: pending.chapter_id,
                version_id: pending.version_id,
                sha256,
                size_bytes,
            }
        })
        .collect();
    let bucket = "tor-private-s349-ci";
    assert_eq!(
        store
            .finish_public_append(actor, book, &key, &sources, bucket, &editions)
            .await,
        Err(AuthorError::Conflict)
    );
    for edition in &editions {
        store
            .mark_import_verified(actor, &key, bucket, edition)
            .await
            .unwrap();
    }
    assert_eq!(
        store
            .finish_import(actor, book, &key, &sources, bucket, &editions)
            .await,
        Err(AuthorError::Conflict)
    );
    for _ in 0..2 {
        assert_eq!(
            store
                .finish_public_append(actor, book, &key, &sources, bucket, &editions)
                .await,
            Ok(2)
        );
    }
    assert!(matches!(
        store
            .prepare_public_append(actor, book, &"b".repeat(43), &sources)
            .await,
        Err(AuthorError::Conflict)
    ));
    let exact: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM chapters c
         JOIN chapter_working_drafts d ON d.chapter_id=c.id
         JOIN chapter_versions v ON v.id=d.version_id AND v.chapter_id=c.id
         JOIN free_chapter_storage_objects f ON f.chapter_id=c.id AND f.version_id=v.id
         WHERE c.book_id=$1 AND c.visibility='draft' AND v.body_markdown IS NULL
           AND NOT EXISTS(SELECT 1 FROM chapter_publications p WHERE p.chapter_id=c.id)
           AND NOT EXISTS(SELECT 1 FROM chapter_first_release_events e WHERE e.chapter_id=c.id)",
    )
    .bind(book)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(exact, 2);
    for edition in &editions {
        let owned = store
            .owned(actor, book, edition.chapter_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(owned.version_id, edition.version_id);
        assert!(!owned.published);
        assert!(!owned.stored_in_pack);
    }
    pool.close().await;
}
