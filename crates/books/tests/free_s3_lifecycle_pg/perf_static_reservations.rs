//! PERF-STATIC-07: stable reservation order and durable per-object checkpoints.
use super::{fixture, metadata};
use tor_books::{
    repositories::free_s3_publish::VerifiedFreeImportEdition,
    services::{
        authoring::AuthorError,
        chapter_file_import::{ImportedChapter, MAX_IMPORT_CHAPTERS},
    },
};
use tor_contracts::reader_manifest::reader_blocks;

#[tokio::test]
#[ignore = "requires disposable PostgreSQL18 /tor_ci"]
async fn s349_perf_static_reservation_batch_and_checkpoint_retry() {
    let (pool, actor, book, store) = fixture("perf-static-reserve-batch", "draft").await;
    // Reverse chapter numbers: return order must follow input index, not number
    // or an assumed sequence allocation/RETURNING order.
    let max_chapters = i32::try_from(MAX_IMPORT_CHAPTERS).unwrap();
    let sources: Vec<_> = (1..=max_chapters)
        .rev()
        .map(|n| ImportedChapter {
            number: n,
            title: format!("Глава {n}"),
            body: format!("Начало {n}😀\n\nКонец"),
        })
        .collect();
    let key = "r".repeat(43);
    let reserved = store
        .prepare_import(actor, book, &key, &sources)
        .await
        .unwrap();
    assert_eq!(reserved.len(), MAX_IMPORT_CHAPTERS);
    assert!(reserved.iter().all(|row| !row.verified));
    let rows = sqlx::query_as::<_, (i32, i64, i64, i32, String, Vec<u8>, i64, Vec<i32>, i32, i32)>(
        "SELECT chapter_index,chapter_id,version_id,chapter_no,title,content_sha256,size_bytes,
                block_utf16_lengths,last_readable_block_index,last_readable_char_offset
         FROM free_chapter_import_reservations
         WHERE user_id=$1 AND command_key=$2 AND book_id=$3 ORDER BY chapter_index",
    )
    .bind(actor)
    .bind(&key)
    .bind(book)
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(rows.len(), MAX_IMPORT_CHAPTERS);
    for (index, ((row, source), ids)) in rows.iter().zip(&sources).zip(&reserved).enumerate() {
        let (_, sha, size) = metadata(&source.body);
        let lengths: Vec<i32> = reader_blocks(&source.body)
            .iter()
            .map(|block| i32::try_from(block.encode_utf16().count()).unwrap())
            .collect();
        assert_eq!(row.0, i32::try_from(index).unwrap());
        assert_eq!((row.1, row.2), (ids.chapter_id, ids.version_id));
        assert_eq!(row.3, source.number);
        assert_eq!(row.4, source.title);
        assert_eq!(row.5.as_slice(), sha.as_slice());
        assert_eq!(row.6, i64::try_from(size).unwrap());
        assert_eq!(row.7, lengths);
        assert_eq!(row.8, i32::try_from(lengths.len()).unwrap());
        assert_eq!(row.9, *lengths.last().unwrap());
    }

    let bucket = "tor-private-s349-ci";
    let (_, sha256, size_bytes) = metadata(&sources[0].body);
    let edition = VerifiedFreeImportEdition {
        chapter_id: reserved[0].chapter_id,
        version_id: reserved[0].version_id,
        sha256,
        size_bytes,
    };
    let (first, retry) = tokio::join!(
        store.mark_import_verified(actor, &key, bucket, &edition),
        store.mark_import_verified(actor, &key, bucket, &edition)
    );
    assert_eq!(first, Ok(()));
    assert_eq!(retry, Ok(()));
    assert_eq!(
        store
            .mark_import_verified(actor, &key, "wrong-private-bucket", &edition)
            .await,
        Err(AuthorError::Conflict)
    );
    assert_eq!(
        store
            .mark_import_verified(actor + 1, &key, bucket, &edition)
            .await,
        Err(AuthorError::Conflict)
    );
    assert_eq!(
        store
            .mark_import_verified(actor, &"s".repeat(43), bucket, &edition)
            .await,
        Err(AuthorError::Conflict)
    );
    let wrong = VerifiedFreeImportEdition {
        chapter_id: reserved[1].chapter_id,
        ..edition
    };
    assert_eq!(
        store
            .mark_import_verified(actor, &key, bucket, &wrong)
            .await,
        Err(AuthorError::Conflict)
    );
    let replay = store
        .prepare_import(actor, book, &key, &sources)
        .await
        .unwrap();
    assert_eq!(replay.len(), reserved.len());
    for (index, (before, after)) in reserved.iter().zip(replay).enumerate() {
        assert_eq!(before.chapter_id, after.chapter_id);
        assert_eq!(before.version_id, after.version_id);
        assert_eq!(after.verified, index == 0);
    }
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM free_chapter_import_uploads u
         JOIN free_chapter_import_reservations r ON r.version_id=u.version_id
         WHERE r.book_id=$1",
    )
    .bind(book)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(count, 1);
    let live: i64 = sqlx::query_scalar("SELECT count(*) FROM chapters WHERE book_id=$1")
        .bind(book)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(live, 0, "reservations must not create visible chapters");
    pool.close().await;
}
