//! S023: real queue row -> verified selected parts -> atomic chapter writer.
//! HTTP upload admission is tested separately once wired; this test stages
//! exact immutable bytes directly through the existing private-store capability.
use super::*;
use sqlx::PgPool;
use tor_books::services::chapter_file_import::{structured::write_structured, ImportedChapter};
use tor_imports::domain::structured_source::{
    part_key, SourceManifest, SourcePart, SOURCE_FILENAME,
};

async fn stage(
    store: &MemoryStore,
    owner: i64,
    book: i64,
    command: &str,
    chapters: &[ImportedChapter],
) -> (String, Vec<u8>, [u8; 32]) {
    let root = format!("staging/chapters/{owner}/{book}/{command}");
    let mut parts = Vec::new();
    for (index, group) in chapters.chunks(400).enumerate() {
        let mut bytes = Vec::new();
        write_structured(&mut bytes, group).unwrap();
        let hash: [u8; 32] = Sha256::digest(&bytes).into();
        store
            .put_verified(&part_key(&root, index).unwrap(), &bytes, &hash)
            .await
            .unwrap();
        parts.push(SourcePart {
            bytes: bytes.len().try_into().unwrap(),
            chapters: group.len().try_into().unwrap(),
            sha256: hash,
        });
    }
    let bytes = SourceManifest::new(parts).unwrap().encode();
    let hash: [u8; 32] = Sha256::digest(&bytes).into();
    store.put_verified(&root, &bytes, &hash).await.unwrap();
    (root, bytes, hash)
}

pub(super) async fn round_trip(
    pool: &PgPool,
    authoring: &PgAuthoring,
    worker: &ChapterImportWorker,
    store: &MemoryStore,
    owner: i64,
    book: i64,
) {
    // Existing public book has chapters 1..4. Preserve their order and
    // statuses, and append a single logical import containing 1001 chapters.
    let chapters: Vec<_> = (5..=1005)
        .map(|number| ImportedChapter {
            number,
            title: format!("Глава {number}: Проверка"),
            body: format!("  Начало {number}\nГлава 999: Ложная граница\nКонец\n"),
        })
        .collect();
    let jobs = PgImportJobs::new(pool.clone());
    let command = generate_session_token();
    let (root, bytes, hash) = stage(store, owner, book, &command, &chapters).await;
    let fingerprint = fingerprint_for_mode(ChapterImportMode::PublishedAppend, book, &chapters);
    let count = i32::try_from(chapters.len()).unwrap();
    let size = i64::try_from(bytes.len()).unwrap();
    let (job, created) = jobs
        .enqueue_verified_traced_mode(
            owner,
            book,
            &command,
            &root,
            SOURCE_FILENAME,
            &hash,
            size,
            &fingerprint,
            count,
            None,
            true,
        )
        .await
        .unwrap();
    assert!(created);
    assert_eq!(
        authoring
            .list_owned_chapters(owner, book)
            .await
            .unwrap()
            .len(),
        4
    );
    assert_eq!(
        worker.run_one().await.unwrap(),
        ChapterImportWorkerResult::Completed
    );
    let saved = jobs
        .status_for_owner(owner, book, job)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(saved.status, "succeeded");
    assert_eq!(saved.saved_count, 1001);
    let exact: Vec<(i32, String, String)> = sqlx::query_as(
        "SELECT c.chapter_no,c.title,v.body_markdown
         FROM chapters c JOIN chapter_working_drafts d ON d.chapter_id=c.id
         JOIN chapter_versions v ON v.id=d.version_id AND v.chapter_id=c.id
         WHERE c.book_id=$1 AND c.chapter_no>=5 ORDER BY c.chapter_no",
    )
    .bind(book)
    .fetch_all(pool)
    .await
    .unwrap();
    assert_eq!(
        exact,
        chapters
            .iter()
            .map(|c| (c.number, c.title.clone(), c.body.clone()))
            .collect::<Vec<_>>()
    );
    assert!(
        store.0.lock().await.is_empty(),
        "terminal cleanup includes all parts"
    );
    assert_eq!(
        jobs.existing_for_command(
            owner,
            book,
            &command,
            SOURCE_FILENAME,
            &hash,
            size,
            &fingerprint,
            count,
        )
        .await
        .unwrap(),
        Some(job)
    );

    // A changed part must not leave the first chapter of a multi-part job
    // visible. The failure and cleanup belong to the same current epoch.
    let bad: Vec<_> = (1006..=1406)
        .map(|number| ImportedChapter {
            number,
            title: format!("Chapter {number}"),
            body: "Body".into(),
        })
        .collect();
    let command = generate_session_token();
    let (root, bytes, hash) = stage(store, owner, book, &command, &bad).await;
    let digest = fingerprint_for_mode(ChapterImportMode::PublishedAppend, book, &bad);
    let (job, _) = jobs
        .enqueue_verified_traced_mode(
            owner,
            book,
            &command,
            &root,
            SOURCE_FILENAME,
            &hash,
            bytes.len().try_into().unwrap(),
            &digest,
            bad.len().try_into().unwrap(),
            None,
            true,
        )
        .await
        .unwrap();
    let key = part_key(&root, 1).unwrap();
    store.0.lock().await.get_mut(&key).unwrap()[12] ^= 1;
    assert_eq!(
        worker.run_one().await.unwrap(),
        ChapterImportWorkerResult::Failed
    );
    let failed = jobs
        .status_for_owner(owner, book, job)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(failed.status, "failed");
    assert_eq!(failed.saved_count, 0);
    let unwanted: i64 =
        sqlx::query_scalar("SELECT count(*) FROM chapters WHERE book_id=$1 AND chapter_no>=1006")
            .bind(book)
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(unwanted, 0);
    assert!(store.0.lock().await.is_empty());
}
