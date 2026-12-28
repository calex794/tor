//! PERF-STATIC-09: exact bounded PACK admission and immutable membership on PG18.
use super::{fixture, metadata};
use tor_books::{
    repositories::{
        free_pack_attach::PgFreePackCatalog, free_s3_publish::VerifiedFreeImportEdition,
    },
    services::{authoring::AuthorError, chapter_file_import::ImportedChapter},
};
use tor_contracts::drop_pack::{PackPlacementFrame, PackPlacementReceipt, PackPlacementTarget};

#[tokio::test]
#[ignore = "requires disposable PostgreSQL18 /tor_ci"]
async fn s349_perf_static_pack_admission_preserves_exact_membership() {
    let (pool, actor, book, store) = fixture("perf-static-pack-admission", "draft").await;
    let sources: Vec<_> = (1..=64)
        .map(|number| ImportedChapter {
            number,
            title: format!("Chapter {number}"),
            body: format!("Chapter {number} 😀"),
        })
        .collect();
    let key = "x".repeat(43);
    let reserved = store
        .prepare_import(actor, book, &key, &sources)
        .await
        .unwrap();
    let bucket = "tor-private-s349-ci";
    let mut editions = Vec::with_capacity(sources.len());
    for (source, ids) in sources.iter().zip(reserved) {
        let (_, sha256, size_bytes) = metadata(&source.body);
        let edition = VerifiedFreeImportEdition {
            chapter_id: ids.chapter_id,
            version_id: ids.version_id,
            sha256,
            size_bytes,
        };
        store
            .mark_import_verified(actor, &key, bucket, &edition)
            .await
            .unwrap();
        editions.push(edition);
    }
    assert_eq!(
        store
            .finish_import(actor, book, &key, &sources, bucket, &editions)
            .await,
        Ok(64)
    );

    // Synthetic descriptor only: admission authorizes no PACK bytes or reads.
    // Reverse the frame order to exercise the exact input-position join.
    let frames: Vec<_> = editions
        .iter()
        .rev()
        .enumerate()
        .map(|(index, edition)| PackPlacementFrame {
            chapter_id: edition.chapter_id,
            version_id: edition.version_id,
            content_sha256: edition.sha256,
            size_bytes: edition.size_bytes,
            frame_offset: index as u64 * 100,
            frame_bytes: 100,
        })
        .collect();
    let pack_key = format!("private/free-packs/ci/perf-static-admission-{book}.zst");
    let receipt = PackPlacementReceipt {
        target: PackPlacementTarget {
            bucket: bucket.to_owned(),
            manifest_key: pack_key.replace(".zst", ".manifest.json"),
            pack_key,
            pack_sha256: [31; 32],
            manifest_sha256: [41; 32],
            pack_bytes: 7_000,
            manifest_bytes: 16_000,
            seek_table_start: 6_400,
        },
        frames,
    };
    let repo = PgFreePackCatalog::new(pool.clone());
    let last = receipt.frames.len() - 1;
    let mut wrong = receipt.clone();
    wrong.frames[last].content_sha256 = [9; 32];
    assert_eq!(
        repo.schedule_pack_job(actor, book, &wrong).await,
        Err(AuthorError::Conflict)
    );
    let mut wrong = receipt.clone();
    wrong.frames[last].version_id = receipt.frames[0].version_id;
    assert_eq!(
        repo.schedule_pack_job(actor, book, &wrong).await,
        Err(AuthorError::Conflict)
    );
    let mut duplicate = receipt.clone();
    duplicate.frames[last] = receipt.frames[0].clone();
    assert_eq!(
        repo.schedule_pack_job(actor, book, &duplicate).await,
        Err(AuthorError::Invalid)
    );

    sqlx::query("UPDATE chapters SET admin_hold=true WHERE id=$1")
        .bind(receipt.frames[last].chapter_id)
        .execute(&pool)
        .await
        .unwrap();
    assert_eq!(
        repo.schedule_pack_job(actor, book, &receipt).await,
        Err(AuthorError::Conflict)
    );
    assert_eq!(
        repo.schedule_pack_job(actor + 1, book, &receipt).await,
        Err(AuthorError::Conflict)
    );
    let jobs: i64 = sqlx::query_scalar("SELECT count(*) FROM free_pack_jobs WHERE book_id=$1")
        .bind(book)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(
        jobs, 0,
        "invalid last member must leave no job or membership"
    );

    sqlx::query("UPDATE chapters SET admin_hold=false WHERE id=$1")
        .bind(receipt.frames[last].chapter_id)
        .execute(&pool)
        .await
        .unwrap();
    let job = repo.schedule_pack_job(actor, book, &receipt).await.unwrap();
    assert_eq!(
        repo.schedule_pack_job(actor, book, &receipt).await,
        Ok(job),
        "replay must reuse the immutable job and membership"
    );
    let members: Vec<(i64, i64)> = sqlx::query_as(
        "SELECT chapter_id,version_id FROM free_pack_job_members
         WHERE job_id=$1 ORDER BY chapter_id,version_id",
    )
    .bind(job)
    .fetch_all(&pool)
    .await
    .unwrap();
    let mut expected: Vec<_> = receipt
        .frames
        .iter()
        .map(|frame| (frame.chapter_id, frame.version_id))
        .collect();
    expected.sort_unstable();
    assert_eq!(members, expected);
    let spec: String =
        sqlx::query_scalar("SELECT spec_text FROM free_pack_job_specs WHERE job_id=$1")
            .bind(job)
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(
        serde_json::from_str::<PackPlacementReceipt>(&spec).unwrap(),
        receipt
    );
    let active: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM free_edition_active_storage a
         JOIN chapters c ON c.id=a.chapter_id WHERE c.book_id=$1",
    )
    .bind(book)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(active, 0);
    pool.close().await;
}
