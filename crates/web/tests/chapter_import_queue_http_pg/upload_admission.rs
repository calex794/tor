//! S023 HTTP admission -> immutable selected parts -> real PG queue and writer.
//! The existing suite owns a disposable PG18 book, private fake store and
//! authenticated browser cookies. No production service is contacted.
use super::*;
use sqlx::PgPool;
use tor_books::services::chapter_file_import::{structured::write_structured, ImportedChapter};
use tor_imports::repositories::uploads::{PartClaim, PgImportUploads};

struct UploadRequest<'a> {
    app: &'a Router,
    book: i64,
    cookies: &'a str,
    csrf: &'a str,
    command: &'a str,
}

impl UploadRequest<'_> {
    async fn post(&self, action: &str, bytes: Vec<u8>, binary: bool) -> (StatusCode, Value) {
        let request = Request::builder()
            .uri(format!(
                "/me/books/{}/chapters/import-queue?upload={action}",
                self.book
            ))
            .method("POST")
            .header(header::COOKIE, self.cookies)
            .header(header::ORIGIN, ORIGIN)
            .header("x-csrf-token", self.csrf)
            .header("x-import-command", self.command)
            .header(
                header::CONTENT_TYPE,
                if binary {
                    "application/octet-stream"
                } else {
                    "application/json"
                },
            )
            .body(Body::from(bytes))
            .unwrap();
        let response = self.app.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let body = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
        let value = serde_json::from_slice(&body)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&body).into_owned()));
        (status, value)
    }

    async fn begin(&self, spec: &Value) -> (StatusCode, Value) {
        self.post("begin", serde_json::to_vec(spec).unwrap(), false)
            .await
    }

    async fn part(&self, index: usize, bytes: &[u8]) -> (StatusCode, Value) {
        self.post(&format!("part&index={index}"), bytes.to_vec(), true)
            .await
    }

    async fn finish(&self) -> (StatusCode, Value) {
        self.post("finish", Vec::new(), false).await
    }
}

async fn build(pool: &PgPool, book: i64, groups: &[&[ImportedChapter]]) -> (Value, Vec<Vec<u8>>) {
    let (revision, highest, public, visible, reviewed_digest): (i64, i32, bool, bool, Vec<u8>) =
        sqlx::query_as(
        "SELECT b.chapter_display_order_revision,
                COALESCE((SELECT MAX(c.chapter_no) FROM chapters c WHERE c.book_id=b.id),0),
                b.visibility='public', b.visibility='public' AND b.visibility_status='active',
                tor_import_toc_digest(b.id,b.owner_user_id)
         FROM books b WHERE id=$1",
    )
    .bind(book)
    .fetch_one(pool)
    .await
    .unwrap();
    let mut parts = Vec::new();
    let mut descriptors = Vec::new();
    let chapters: Vec<_> = groups
        .iter()
        .flat_map(|group| group.iter().cloned())
        .collect();
    for group in groups {
        let mut bytes = Vec::new();
        write_structured(&mut bytes, group).unwrap();
        let hash: [u8; 32] = Sha256::digest(&bytes).into();
        descriptors.push(json!({
            "bytes":bytes.len(),"chapters":group.len(),"sha256":fingerprint_hex(&hash),
        }));
        parts.push(bytes);
    }
    let fingerprint = fingerprint_for_mode(ChapterImportMode::PublishedAppend, book, &chapters);
    (
        json!({
            "fingerprint":fingerprint_hex(&fingerprint),
            "reviewed_digest":fingerprint_hex(&reviewed_digest.try_into().unwrap()),
            "reviewed_revision":revision.to_string(),
            "reviewed_highest":highest,
            "public_book":public,
            "reader_visible_book":visible,
            "publish_now":false,
            "parts":descriptors,
        }),
        parts,
    )
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn exercise(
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
    // Existing fixture has chapters through 1005, including 1001 from the
    // preceding direct queue test. The next part exceeds the legacy 2 MiB
    // JSON body limit and proves that only this scoped intake accepts it.
    let chapters: Vec<_> = (1006..=1506)
        .map(|number| ImportedChapter {
            number,
            title: format!("Chapter {number}"),
            body: format!(
                "  Начало {number}\nГлава 999: ложная граница\n{}\n",
                "x".repeat(5000)
            ),
        })
        .collect();
    let (spec, parts) = build(pool, book, &[&chapters[..451], &chapters[451..]]).await;
    assert!(parts[0].len() > 2 * 1024 * 1024);
    let command = generate_session_token();
    let request = UploadRequest {
        app,
        book,
        cookies: owner_cookie,
        csrf,
        command: &command,
    };
    let foreign = UploadRequest {
        cookies: stranger_cookie,
        ..request
    };
    let bad_csrf = UploadRequest {
        csrf: "invalid",
        ..request
    };
    assert_eq!(bad_csrf.begin(&spec).await.0, StatusCode::FORBIDDEN);
    assert_eq!(foreign.begin(&spec).await.0, StatusCode::NOT_FOUND);
    assert_eq!(foreign.part(0, &parts[0]).await.0, StatusCode::NOT_FOUND);
    assert!(store.0.lock().await.is_empty());

    assert_eq!(
        request.post("probe", Vec::new(), false).await.1["status"],
        "missing"
    );
    assert_eq!(foreign.post("probe", Vec::new(), false).await.0, StatusCode::NOT_FOUND);
    assert!(store.0.lock().await.is_empty());
    let (status, started) = request.begin(&spec).await;
    assert_eq!(status, StatusCode::OK, "{started}");
    assert_eq!(started["verified_mask"], 0);
    assert_eq!(started["parts"], 2);
    assert_eq!(request.begin(&spec).await.1, started);
    assert!(
        store.0.lock().await.is_empty(),
        "manifest admission never stores text"
    );
    let other_command = generate_session_token();
    let other = UploadRequest {
        command: &other_command,
        ..request
    };
    assert_eq!(other.begin(&spec).await.0, StatusCode::CONFLICT);
    let mut changed = spec.clone();
    changed["fingerprint"] = json!("f".repeat(64));
    assert_eq!(request.begin(&changed).await.0, StatusCode::CONFLICT);
    assert_eq!(request.finish().await.0, StatusCode::CONFLICT);

    let mut wrong = parts[0].clone();
    wrong[12] ^= 1;
    assert_eq!(
        request.part(0, &wrong).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert!(store.0.lock().await.is_empty());
    assert_eq!(request.part(2, &parts[0]).await.0, StatusCode::BAD_REQUEST);
    let (status, receipt) = request.part(0, &parts[0]).await;
    assert_eq!(status, StatusCode::OK, "{receipt}");
    assert_eq!(receipt["received"], true);
    assert_eq!(request.part(0, &parts[0]).await.0, StatusCode::OK);
    assert_eq!(
        request.part(0, &wrong).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(request.begin(&spec).await.1["verified_mask"], 1);
    let (_, probe) = request.post("probe", Vec::new(), false).await;
    assert_eq!(probe["status"], "uploading");
    assert_eq!(probe["verified_mask"], 1);
    assert_eq!(store.0.lock().await.len(), 1);
    assert_eq!(request.finish().await.0, StatusCode::CONFLICT);

    // Reclaim a lost in-flight request after its lease expires. The old
    // request cannot subsequently acknowledge its stale part ticket.
    let uploads = PgImportUploads::new(pool.clone());
    let PartClaim::Acquired(stale) = uploads.claim_part(owner, book, &command, 1).await.unwrap()
    else {
        panic!("missing part must acquire a lease");
    };
    assert_eq!(request.part(1, &parts[1]).await.0, StatusCode::CONFLICT);
    sqlx::query(
        "UPDATE chapter_import_upload_sessions SET lease_until=now()-INTERVAL '1 second'
         WHERE actor_user_id=$1 AND command_key=$2",
    )
    .bind(owner)
    .bind(&command)
    .execute(pool)
    .await
    .unwrap();
    assert_eq!(request.part(1, &parts[1]).await.0, StatusCode::OK);
    assert!(!uploads.complete_part(&stale).await.unwrap());
    assert_eq!(request.begin(&spec).await.1["verified_mask"], 3);

    let (status, queued) = request.finish().await;
    assert_eq!(status, StatusCode::OK, "{queued}");
    let job = queued["job_id"].as_i64().unwrap();
    assert_eq!(request.finish().await.1["job_id"], job);
    assert_eq!(request.post("probe", Vec::new(), false).await.1["job_id"], job);
    assert_eq!(store.0.lock().await.len(), 3);
    let before: i64 =
        sqlx::query_scalar("SELECT count(*) FROM chapters WHERE book_id=$1 AND chapter_no>=1006")
            .bind(book)
            .fetch_one(pool)
            .await
            .unwrap();
    assert_eq!(before, 0);
    assert_eq!(
        worker.run_one().await.unwrap(),
        ChapterImportWorkerResult::Completed
    );
    assert!(store.0.lock().await.is_empty());
    let status = PgImportJobs::new(pool.clone())
        .status_for_owner(owner, book, job)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(status.saved_count, 501);
    let last: String = sqlx::query_scalar(
        "SELECT v.body_markdown FROM chapters c JOIN chapter_working_drafts d ON d.chapter_id=c.id
         JOIN chapter_versions v ON v.id=d.version_id AND v.chapter_id=c.id
         WHERE c.book_id=$1 AND c.chapter_no=1506",
    )
    .bind(book)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(last, chapters.last().unwrap().body);
    assert_eq!(request.finish().await.1["status"], "succeeded");
    assert_eq!(request.post("probe", Vec::new(), false).await.1["status"], "succeeded");
    assert_eq!(request.begin(&spec).await.1["job_id"], job);
    assert!(
        store.0.lock().await.is_empty(),
        "terminal replay cannot restage data"
    );

    // Abandoned and explicitly cancelled uploads release their quota only
    // after fenced deletion. The same command cannot be resurrected.
    let next = [ImportedChapter {
        number: 1507,
        title: "Next".into(),
        body: "body".into(),
    }];
    let (spec, parts) = build(pool, book, &[&next]).await;
    // A changed title must invalidate the reviewed state even with the
    // same highest occupied number and the same display-order revision.
    let original_title: String = sqlx::query_scalar(
        "SELECT title FROM chapters WHERE book_id=$1 AND chapter_no=1",
    )
    .bind(book)
    .fetch_one(pool)
    .await
    .unwrap();
    let renamed = format!("{original_title}!");
    let command = generate_session_token();
    let request = UploadRequest { app, book, cookies: owner_cookie, csrf, command: &command };
    sqlx::query("UPDATE chapters SET title=$2 WHERE book_id=$1 AND chapter_no=1")
        .bind(book)
        .bind(&renamed)
        .execute(pool)
        .await
        .unwrap();
    assert_eq!(request.begin(&spec).await.0, StatusCode::CONFLICT);
    let absent_command = generate_session_token();
    let absent = UploadRequest {
        app,
        book,
        cookies: owner_cookie,
        csrf,
        command: &absent_command,
    };
    let metadata = serde_json::to_vec(&spec).unwrap();
    // Cancellation must work despite stale TOC, before any successful
    // admission, and must not reopen that command after the TOC is restored.
    assert_eq!(absent.post("probe", Vec::new(), false).await.1["status"], "missing");
    assert_eq!(absent.post("abandon", metadata.clone(), false).await.1["cancelled"], true);
    assert_eq!(absent.post("abandon", metadata, false).await.1["cancelled"], true);
    assert_eq!(absent.post("probe", Vec::new(), false).await.1["status"], "discarded");
    assert!(store.0.lock().await.is_empty());
    sqlx::query("UPDATE chapters SET title=$2 WHERE book_id=$1 AND chapter_no=1")
        .bind(book)
        .bind(&original_title)
        .execute(pool)
        .await
        .unwrap();
    assert_eq!(absent.begin(&spec).await.0, StatusCode::CONFLICT);
    assert_eq!(request.begin(&spec).await.0, StatusCode::OK);
    assert_eq!(request.part(0, &parts[0]).await.0, StatusCode::OK);
    let (status, queued) = request.finish().await;
    assert_eq!(status, StatusCode::OK, "{queued}");
    let job = queued["job_id"].as_i64().unwrap();
    sqlx::query("UPDATE chapters SET title=$2 WHERE book_id=$1 AND chapter_no=1")
        .bind(book)
        .bind(&renamed)
        .execute(pool)
        .await
        .unwrap();
    assert_eq!(worker.run_one().await.unwrap(), ChapterImportWorkerResult::Failed);
    let failed = PgImportJobs::new(pool.clone())
        .status_for_owner(owner, book, job)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(failed.status, "failed");
    assert_eq!(failed.saved_count, 0);
    let exists: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM chapters WHERE book_id=$1 AND chapter_no=1507)",
    )
    .bind(book)
    .fetch_one(pool)
    .await
    .unwrap();
    assert!(!exists);
    assert!(store.0.lock().await.is_empty());
    sqlx::query("UPDATE chapters SET title=$2 WHERE book_id=$1 AND chapter_no=1")
        .bind(book)
        .bind(&original_title)
        .execute(pool)
        .await
        .unwrap();

    // A valid immediate-publication fingerprint cannot override the
    // explicit delayed-publication choice retained by the admission.
    let mut mismatched = spec.clone();
    mismatched["fingerprint"] = json!(fingerprint_hex(&fingerprint_for_mode(
        ChapterImportMode::ImmediateAppend, book, &next,
    )));
    let command = generate_session_token();
    let request = UploadRequest { app, book, cookies: owner_cookie, csrf, command: &command };
    assert_eq!(request.begin(&mismatched).await.0, StatusCode::OK);
    assert_eq!(request.part(0, &parts[0]).await.0, StatusCode::OK);
    let (status, queued) = request.finish().await;
    assert_eq!(status, StatusCode::OK, "{queued}");
    let job = queued["job_id"].as_i64().unwrap();
    assert_eq!(worker.run_one().await.unwrap(), ChapterImportWorkerResult::Failed);
    let failed = PgImportJobs::new(pool.clone())
        .status_for_owner(owner, book, job)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(failed.saved_count, 0);
    assert!(store.0.lock().await.is_empty());

    for expired in [false, true] {
        let command = generate_session_token();
        let request = UploadRequest {
            app,
            book,
            cookies: owner_cookie,
            csrf,
            command: &command,
        };
        assert_eq!(request.begin(&spec).await.0, StatusCode::OK);
        assert_eq!(request.part(0, &parts[0]).await.0, StatusCode::OK);
        if expired {
            sqlx::query(
                "UPDATE chapter_import_upload_sessions
                 SET created_at=now()-INTERVAL '2 hours',expires_at=now()-INTERVAL '1 hour'
                 WHERE actor_user_id=$1 AND command_key=$2",
            )
            .bind(owner)
            .bind(&command)
            .execute(pool)
            .await
            .unwrap();
            assert_eq!(
                worker.run_one().await.unwrap(),
                ChapterImportWorkerResult::Idle
            );
        } else {
            assert_eq!(
                request.post("cancel", Vec::new(), false).await.0,
                StatusCode::OK
            );
        }
        assert!(store.0.lock().await.is_empty());
        assert_eq!(request.begin(&spec).await.0, StatusCode::CONFLICT);
        assert_eq!(request.finish().await.0, StatusCode::CONFLICT);
    }
}
