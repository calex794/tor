//! PERF-STATIC-06: maximum bounded SINGLE metadata finalization on real PG18.
use super::{count, fixture, job, metadata};
use tor_books::{
    repositories::free_s3_publish::VerifiedFreeImportEdition,
    services::{
        authoring::AuthorError,
        chapter_file_import::{ImportedChapter, MAX_IMPORT_CHAPTERS},
    },
};

#[tokio::test]
#[ignore = "requires disposable PostgreSQL18 /tor_ci"]
async fn s349_perf_static_max_batch_proofs_materialization_and_replay() {
    let (pool, actor, book, store) = fixture("perf-static-max-batch", "draft").await;
    let sources: Vec<_> = (1..=MAX_IMPORT_CHAPTERS)
        .map(|n| ImportedChapter {
            number: n as i32,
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
        Ok(MAX_IMPORT_CHAPTERS)
    );
    assert_eq!(
        store
            .finish_import(actor, book, &key, &sources, bucket, &mismatched)
            .await,
        Ok(MAX_IMPORT_CHAPTERS),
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
    assert_eq!(exact, MAX_IMPORT_CHAPTERS as i64);
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM chapters WHERE book_id=$1",
            book
        )
        .await,
        MAX_IMPORT_CHAPTERS as i64
    );
    let status: (String, i32) =
        sqlx::query_as("SELECT status,saved_count FROM chapter_import_jobs WHERE id=$1")
            .bind(job_id)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(status, ("succeeded".to_owned(), MAX_IMPORT_CHAPTERS as i32));
    let visibility: String = sqlx::query_scalar("SELECT visibility FROM books WHERE id=$1")
        .bind(book)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(visibility, "draft");
    pool.close().await;
}
