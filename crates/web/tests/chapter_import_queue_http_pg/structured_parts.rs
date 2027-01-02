//! S023: real queue row -> verified selected parts -> atomic chapter writer.
//! Test stages exact bytes through the private-store capability and obtains
//! the same fenced admission receipt as the HTTP upload route.
use super::*;
use sqlx::PgPool;
use tor_books::services::chapter_file_import::{structured::write_structured, ImportedChapter};
use tor_imports::{
    domain::structured_source::{part_key, SourceManifest, SourcePart, SOURCE_FILENAME},
    repositories::uploads::{BeginUpload, PartClaim, PgImportUploads, ReviewedToc, UploadSpec},
};

async fn queue_verified(
    pool: &PgPool,
    owner: i64,
    book: i64,
    command: &str,
    bytes: &[u8],
    fingerprint: [u8; 32],
) -> i64 {
    let (revision, highest, public_book, reader_visible_book, digest): (
        i64,
        i32,
        bool,
        bool,
        Vec<u8>,
    ) = sqlx::query_as(
        "SELECT b.chapter_display_order_revision,
                COALESCE((SELECT MAX(c.chapter_no) FROM chapters c WHERE c.book_id=b.id),0),
                b.visibility='public', b.visibility='public' AND b.visibility_status='active',
                tor_import_toc_digest(b.id,b.owner_user_id)
         FROM books b WHERE id=$1 AND owner_user_id=$2",
    )
    .bind(book)
    .bind(owner)
    .fetch_one(pool)
    .await
    .unwrap();
    let spec = UploadSpec {
        manifest: SourceManifest::decode(bytes).unwrap(),
        fingerprint,
        reviewed_digest: digest.try_into().unwrap(),
        reviewed: ReviewedToc {
            revision,
            highest,
            public_book,
            reader_visible_book,
        },
        publish_now: false,
    };
    let uploads = PgImportUploads::new(pool.clone());
    assert!(matches!(
        uploads.begin(owner, book, command, &spec).await.unwrap(),
        BeginUpload::Uploading(_)
    ));
    for index in 0..spec.manifest.parts().len() {
        let PartClaim::Acquired(lease) =
            uploads.claim_part(owner, book, command, index).await.unwrap()
        else {
            panic!("new fixture part must acquire a lease");
        };
        // The fixture already verified and stored the exact immutable bytes.
        assert!(uploads.complete_part(&lease).await.unwrap());
    }
    let lease = uploads.claim_finish(owner, book, command).await.unwrap();
    uploads.commit_finish(&lease, None).await.unwrap()
}

async fn stage(
    store: &MemoryStore,
    owner: i64,
    book: i64,
    command: &str,
    chapters: &[ImportedChapter],
) -> (String, Vec<u8>, [u8; 32]) {
    let root = format!("staging/chapters/{owner}/{book}/{command}/selected");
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
    let (_, bytes, hash) = stage(store, owner, book, &command, &chapters).await;
    let fingerprint = fingerprint_for_mode(ChapterImportMode::PublishedAppend, book, &chapters);
    let count = i32::try_from(chapters.len()).unwrap();
    let size = i64::try_from(bytes.len()).unwrap();
    let job = queue_verified(pool, owner, book, &command, &bytes, fingerprint).await;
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
    let (root, bytes, _) = stage(store, owner, book, &command, &bad).await;
    let digest = fingerprint_for_mode(ChapterImportMode::PublishedAppend, book, &bad);
    let job = queue_verified(pool, owner, book, &command, &bytes, digest).await;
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

// Exercise the real cancellation endpoint on a claimed job. Staged fixtures
// use the existing private-store port; no HTTP upload session is enabled yet.
#[allow(clippy::too_many_arguments)]
pub(super) async fn cancelled_parts(
    pool: &PgPool,
    app: &Router,
    worker: &ChapterImportWorker,
    store: &MemoryStore,
    owner: i64,
    book: i64,
    owner_cookie: &str,
    stranger_cookie: &str,
    csrf: &str,
) {
    let jobs = PgImportJobs::new(pool.clone());
    let chapters: Vec<_> = (1006..=1406)
        .map(|number| ImportedChapter {
            number,
            title: format!("Chapter {number}"),
            body: "Body".into(),
        })
        .collect();
    for damaged_manifest in [false, true] {
        let command = generate_session_token();
        let (root, bytes, _) = stage(store, owner, book, &command, &chapters).await;
        let digest = fingerprint_for_mode(ChapterImportMode::PublishedAppend, book, &chapters);
        let job = queue_verified(pool, owner, book, &command, &bytes, digest).await;
        let claim = jobs.claim_next().await.unwrap().unwrap();
        assert_eq!(claim.job_id, job);
        let unrelated = format!(
            "staging/chapters/{owner}/{book}/{}/selected",
            generate_session_token()
        );
        let unrelated_part = part_key(&unrelated, 0).unwrap();
        let unrelated_hash: [u8; 32] = Sha256::digest(b"keep").into();
        store
            .put_verified(&unrelated_part, b"keep", &unrelated_hash)
            .await
            .unwrap();
        if damaged_manifest {
            store.0.lock().await.get_mut(&root).unwrap()[0] ^= 1;
        }
        let path = format!("/me/books/{book}/chapters/import-jobs/{job}/cancel");
        let payload = json!({"csrf_token": csrf});
        let (_, foreign) = call(app, &path, "POST", stranger_cookie, Some(payload.clone())).await;
        assert_eq!(
            serde_json::from_str::<Value>(&foreign).unwrap()["cancelled"],
            false
        );
        assert!(store.0.lock().await.contains_key(&root));
        assert!(store
            .0
            .lock()
            .await
            .contains_key(&part_key(&root, 1).unwrap()));
        let (status, cancelled) =
            call(app, &path, "POST", owner_cookie, Some(payload.clone())).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            serde_json::from_str::<Value>(&cancelled).unwrap()["cancelled"],
            true
        );
        {
            let objects = store.0.lock().await;
            assert_eq!(objects.len(), 1);
            assert!(objects.contains_key(&unrelated_part));
        }
        assert!(!jobs
            .fail_if_current(job, claim.epoch, false, "stale_worker")
            .await
            .unwrap());
        assert_eq!(
            worker.run_one().await.unwrap(),
            ChapterImportWorkerResult::Idle
        );
        let (_, replay) = call(app, &path, "POST", owner_cookie, Some(payload)).await;
        assert_eq!(
            serde_json::from_str::<Value>(&replay).unwrap()["cancelled"],
            false
        );
        let status = jobs
            .status_for_owner(owner, book, job)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(status.status, "cancelled");
        assert_eq!(status.saved_count, 0);
        let unwanted: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM chapters WHERE book_id=$1 AND chapter_no>=1006",
        )
        .bind(book)
        .fetch_one(pool)
        .await
        .unwrap();
        assert_eq!(unwanted, 0);
        store.delete(&unrelated_part).await.unwrap();
    }
}
