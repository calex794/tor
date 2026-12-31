//! BOOK-01: real S023 queue + MinIO, append both SINGLE and PACK as drafts.
use super::support::{pg, Fixture};
use sha2::{Digest, Sha256};
use tor_accounts::services::security::generate_session_token;
use tor_books::{
    repositories::{free_s3_publish::PgFreeS3Publication, postgres::PgAuthoring},
    services::chapter_file_import::{fingerprint_for_mode, parse_text, ChapterImportMode},
};
use tor_imports::services::ChapterImportObjectStore;
use tor_web::chapter_import_worker::ChapterImportWorkerResult;

pub(super) async fn verify(packed: bool) {
    let f = Fixture::new(if packed {
        "Public PACK append"
    } else {
        "Public SINGLE append"
    })
    .await;
    // This fixture represents a newly registered Book, not a legacy draft.
    assert_eq!(
        pg(
            &f.url,
            &format!(
                "UPDATE books SET registration_requires_review=true,
                    visibility_status='pending_moderation' WHERE id={}
                 RETURNING visibility",
                f.book
            ),
        ),
        "draft"
    );
    f.enqueue("Глава 1: Original\nOriginal text").await;
    let worker = f.worker(packed);
    assert_eq!(
        worker.run_one().await.unwrap(),
        ChapterImportWorkerResult::Completed
    );
    let authoring = PgAuthoring::new(f.catalog.pool());
    assert_eq!(
        authoring.release_book(f.actor, f.book).await,
        Err(tor_books::services::authoring::AuthorError::Conflict)
    );
    assert_eq!(
        pg(
            &f.url,
            &format!(
                "WITH reviewer AS (
                     INSERT INTO users(email_normalized,display_name,password_hash)
                     VALUES('drop-append-review-{}@tor.example','Independent reviewer','$argon2id$test')
                     RETURNING id
                 ), approval AS (
                     INSERT INTO book_registration_decisions
                         (book_id,reviewer_user_id,outcome,expected_visibility_revision,resulting_visibility_revision)
                     SELECT b.id,r.id,'approved',b.visibility_status_revision,b.visibility_status_revision+1
                     FROM books b CROSS JOIN reviewer r
                     WHERE b.id={} AND b.visibility_status='pending_moderation'
                     RETURNING id,book_id,resulting_visibility_revision
                 )
                 UPDATE books b SET visibility_status='active',
                     visibility_status_revision=approval.resulting_visibility_revision,
                     registration_approval_decision_id=approval.id
                 FROM approval WHERE b.id=approval.book_id RETURNING b.visibility",
                f.book, f.book
            ),
        ),
        "public"
    );
    let before = pg(
        &f.url,
        &format!(
            "SELECT c.id||':'||p.version_id FROM chapters c
             JOIN chapter_publications p ON p.chapter_id=c.id
             WHERE c.book_id={} AND c.chapter_no=1",
            f.book
        ),
    );
    let source = "Глава 2: Append A\nPrivate A\nГлава 3: Append B\nPrivate B";
    let chapters = parse_text("append.txt", source).unwrap();
    let hash: [u8; 32] = Sha256::digest(source.as_bytes()).into();
    let approved = fingerprint_for_mode(ChapterImportMode::PublishedAppend, f.book, &chapters);
    let key = generate_session_token();
    let object = format!("staging/chapters/{}/{}/{key}", f.actor, f.book);
    f.source
        .put_verified(&object, source.as_bytes(), &hash)
        .await
        .unwrap();
    let (job, new) = f
        .jobs()
        .enqueue_verified_traced_mode(
            f.actor,
            f.book,
            &key,
            &object,
            "append.txt",
            &hash,
            source.len() as i64,
            &approved,
            2,
            None,
            true,
        )
        .await
        .unwrap();
    assert!(new);
    assert_eq!(
        worker.run_one().await.unwrap(),
        ChapterImportWorkerResult::Completed
    );
    assert_eq!(
        pg(
            &f.url,
            &format!("SELECT status||':'||saved_count FROM chapter_import_jobs WHERE id={job}"),
        ),
        "succeeded:2"
    );
    assert_eq!(
        pg(
            &f.url,
            &format!("SELECT transport FROM free_chapter_import_transports WHERE job_id={job}"),
        ),
        if packed { "pack" } else { "single" }
    );
    assert_eq!(f.count("chapters"), 3);
    assert_eq!(f.count("chapter_publications"), 1);
    assert_eq!(
        f.count("free_chapter_storage_objects"),
        if packed { 0 } else { 3 }
    );
    let rows: Vec<(i64, i64, i32)> = serde_json::from_str(&pg(
        &f.url,
        &format!(
            "SELECT coalesce(json_agg(json_build_array(c.id,d.version_id,c.chapter_no)
                ORDER BY c.chapter_no),'[]') FROM chapters c
             JOIN chapter_working_drafts d ON d.chapter_id=c.id
             JOIN chapter_versions v ON v.id=d.version_id AND v.chapter_id=c.id
             WHERE c.book_id={} AND c.visibility='draft' AND v.body_markdown IS NULL
               AND NOT EXISTS(SELECT 1 FROM chapter_first_release_events e WHERE e.chapter_id=c.id)",
            f.book
        ),
    ))
    .unwrap();
    assert_eq!(rows.len(), 2);
    let store = PgFreeS3Publication::new(f.catalog.pool());
    let reading = tor_reading::repositories::free_s3_ref::PgFreeS3Ref::new(f.catalog.pool());
    for (row, input) in rows.iter().zip(&chapters) {
        assert!(reading.for_session(row.0, None).await.unwrap().is_none());
        assert!(reading
            .for_active_pack_session(row.0, None)
            .await
            .unwrap()
            .is_none());
        assert_eq!(row.2, input.number);
        let owned = store.owned(f.actor, f.book, row.0).await.unwrap().unwrap();
        assert_eq!(owned.version_id, row.1);
        assert_eq!(owned.stored_in_pack, packed);
        assert!(!owned.published);
        assert!(store
            .owned(f.actor + 1, f.book, row.0)
            .await
            .unwrap()
            .is_none());
    }
    let (chapter, version, _) = rows[0];
    authoring
        .release_pending_free_chapter(f.actor, f.book, chapter, 1, version)
        .await
        .unwrap();
    assert_eq!(f.count("chapter_publications"), 2);
    assert_eq!(
        pg(
            &f.url,
            &format!(
                "SELECT c.id||':'||p.version_id FROM chapters c
                 JOIN chapter_publications p ON p.chapter_id=c.id
                 WHERE c.book_id={} AND c.chapter_no=1",
                f.book
            ),
        ),
        before
    );
}
