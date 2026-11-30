//! Same standalone release-mode PG harness compiled against both revisions.
//! No S3 service, queued job, remote reader, real credentials or real data.
use sha2::{Digest, Sha256};
use sqlx::{postgres::PgPoolOptions, PgPool};
use std::time::Instant;
use tor_books::{
    repositories::free_s3_publish::{PgFreeS3Publication, VerifiedFreeImportEdition},
    services::chapter_file_import::ImportedChapter,
};

async fn seed(pool: &PgPool) -> (i64, i64) {
    let actor: i64 = sqlx::query_scalar(
        "INSERT INTO users(email_normalized,display_name,password_hash)
         VALUES('perf-static-ab@example.invalid','Isolated benchmark','$argon2id$test')
         RETURNING id",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    let book: i64 = sqlx::query_scalar(
        "INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id)
         VALUES('ci:perf-static-ab','ru','Isolated import','draft',$1) RETURNING id",
    )
    .bind(actor)
    .fetch_one(pool)
    .await
    .unwrap();
    (actor, book)
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires fresh isolated /tor_ci database"]
async fn import_ab() {
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    assert!(url.ends_with("/tor_ci") && url.contains("@127.0.0.1:"));
    let n: usize = std::env::var("PERF_AB_CHAPTERS").unwrap().parse().unwrap();
    assert!(matches!(n, 1 | 100 | 500));
    let pool = PgPoolOptions::new()
        .min_connections(1)
        .max_connections(1)
        .connect(&url)
        .await
        .unwrap();
    let (actor, book) = seed(&pool).await;
    let sources: Vec<_> = (1..=n)
        .map(|number| ImportedChapter {
            number: number as i32,
            title: format!("Chapter {number}"),
            body: format!(
                "Chapter {number}\n\n{}",
                "Synthetic text 中文😀\n\n".repeat(30)
            ),
        })
        .collect();
    let bytes: usize = sources.iter().map(|source| source.body.len()).sum();
    assert!(bytes < 700_000);
    let store = PgFreeS3Publication::new(pool.clone());
    let key = "a".repeat(43);
    let bucket = "tor-private-s349-ci";
    let start = Instant::now();
    let reserved = store
        .prepare_import(actor, book, &key, &sources)
        .await
        .unwrap();
    let reserve_us = start.elapsed().as_micros();
    assert_eq!(reserved.len(), n);
    assert!(reserved.iter().all(|row| !row.verified));
    let editions: Vec<_> = sources
        .iter()
        .zip(reserved)
        .map(|(source, row)| VerifiedFreeImportEdition {
            chapter_id: row.chapter_id,
            version_id: row.version_id,
            sha256: Sha256::digest(source.body.as_bytes()).into(),
            size_bytes: source.body.len() as u64,
        })
        .collect();

    // These are synthetic verified metadata receipts, NOT S3 uploads.
    let start = Instant::now();
    for edition in &editions {
        store
            .mark_import_verified(actor, &key, bucket, edition)
            .await
            .unwrap();
    }
    let checkpoint_us = start.elapsed().as_micros();

    let start = Instant::now();
    assert_eq!(
        store
            .finish_import(actor, book, &key, &sources, bucket, &editions)
            .await,
        Ok(n)
    );
    let finalize_us = start.elapsed().as_micros();

    let exact: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM free_chapter_import_reservations r
         JOIN chapters c ON c.id=r.chapter_id AND c.book_id=r.book_id
         JOIN chapter_versions v ON v.id=r.version_id AND v.chapter_id=c.id
         JOIN chapter_version_content_shapes s ON s.chapter_id=c.id AND s.version_id=v.id
         JOIN free_chapter_storage_objects f ON f.chapter_id=c.id AND f.version_id=v.id
         JOIN chapter_publications p ON p.chapter_id=c.id AND p.version_id=v.id
         JOIN free_chapter_import_uploads u ON u.version_id=v.id
         WHERE r.book_id=$1 AND c.chapter_no=r.chapter_no AND c.title=r.title
           AND c.visibility='public' AND c.access_level='free' AND c.price_amount=0
           AND v.version_no=1 AND v.body_markdown IS NULL
           AND v.content_sha256=r.content_sha256 AND s.content_sha256=r.content_sha256
           AND s.block_utf16_lengths=r.block_utf16_lengths
           AND s.last_readable_block_index=r.last_readable_block_index
           AND s.last_readable_char_offset=r.last_readable_char_offset
           AND f.bucket=$2 AND f.sha256=r.content_sha256 AND f.size_bytes=r.size_bytes
           AND u.bucket=f.bucket AND u.content_sha256=f.sha256 AND u.size_bytes=f.size_bytes
           AND f.object_key='private/free-chapters/'||c.id::text||'/'||v.id::text||'.md'",
    )
    .bind(book)
    .bind(bucket)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(exact, n as i64);
    pool.close().await;
    println!(
        "PERF_AB n={n} bytes={bytes} reserve_us={reserve_us} checkpoint_us={checkpoint_us} finalize_us={finalize_us} exact={exact}"
    );
}
