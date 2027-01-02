//! S023 HTTP -> private object store -> PostgreSQL queue -> worker regression.
#[path = "support/book_creation_fixture.rs"]
mod book_creation_fixture;
#[path = "chapter_import_queue_http_pg/structured_parts.rs"]
mod structured_parts;
#[path = "chapter_import_queue_http_pg/upload_admission.rs"]
mod upload_admission;
use async_trait::async_trait;
use axum::{
    body::{to_bytes, Body},
    http::{header, Request, StatusCode},
    Router,
};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    num::NonZeroU32,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::sync::Mutex;
use tor_accounts::{
    repositories::PgAccounts,
    services::security::{generate_session_token, hash_password, session_token_digest},
};
use tor_books::{
    repositories::{postgres::PgAuthoring, PgCatalog},
    services::{
        authoring::new_book,
        chapter_file_import::{fingerprint, fingerprint_for_mode, parse_text, ChapterImportMode},
    },
};
use tor_imports::{
    repositories::postgres::PgImportJobs,
    services::{ChapterImportObjectStore, ChapterImportStoreError as StoreError},
};
use tor_web::chapter_import_worker::{ChapterImportWorker, ChapterImportWorkerResult};
use tower::ServiceExt;

const ORIGIN: &str = "http://127.0.0.1:3098";

#[derive(Clone, Default)]
struct MemoryStore(Arc<Mutex<HashMap<String, Vec<u8>>>>);

#[async_trait]
impl ChapterImportObjectStore for MemoryStore {
    async fn put_verified(
        &self,
        key: &str,
        bytes: &[u8],
        sha256: &[u8; 32],
    ) -> Result<(), StoreError> {
        let actual: [u8; 32] = Sha256::digest(bytes).into();
        if !key.starts_with("staging/chapters/") || bytes.is_empty() || actual != *sha256 {
            return Err(StoreError::Invalid);
        }
        let mut objects = self.0.lock().await;
        if let Some(existing) = objects.get(key) {
            return if existing == bytes {
                Ok(())
            } else {
                Err(StoreError::Conflict)
            };
        }
        objects.insert(key.to_owned(), bytes.to_vec());
        Ok(())
    }

    async fn get_verified(
        &self,
        key: &str,
        expected_size: i64,
        sha256: &[u8; 32],
        max_bytes: usize,
    ) -> Result<Vec<u8>, StoreError> {
        let objects = self.0.lock().await;
        let bytes = objects.get(key).ok_or(StoreError::Unavailable)?;
        if usize::try_from(expected_size).ok() != Some(bytes.len()) || bytes.len() > max_bytes {
            return Err(StoreError::Corrupt);
        }
        let bytes = bytes.clone();
        drop(objects);
        let actual: [u8; 32] = Sha256::digest(&bytes).into();
        if actual != *sha256 {
            return Err(StoreError::Corrupt);
        }
        Ok(bytes)
    }

    async fn delete(&self, key: &str) -> Result<(), StoreError> {
        self.0.lock().await.remove(key);
        Ok(())
    }
}

#[tokio::test]
async fn memory_store_rejects_unrepresentable_and_mismatched_sizes() {
    let store = MemoryStore::default();
    let key = "staging/chapters/numeric-fixture";
    let bytes = b"x";
    let hash: [u8; 32] = Sha256::digest(bytes).into();
    store.put_verified(key, bytes, &hash).await.unwrap();
    assert_eq!(
        store.get_verified(key, 1, &hash, 1).await.unwrap(),
        bytes.to_vec()
    );
    for size in [-1, 0, 2, (1_i64 << 32) + 1, i64::MAX] {
        assert!(matches!(
            store.get_verified(key, size, &hash, 1).await,
            Err(StoreError::Corrupt)
        ));
    }
}

async fn call(
    app: &Router,
    path: &str,
    method: &str,
    cookies: &str,
    json_body: Option<Value>,
) -> (StatusCode, String) {
    let mut request = Request::builder()
        .uri(path)
        .method(method)
        .header(header::COOKIE, cookies);
    if method == "POST" {
        request = request
            .header(header::ORIGIN, ORIGIN)
            .header(header::CONTENT_TYPE, "application/json");
    }
    let body = json_body.map_or_else(Body::empty, |value| Body::from(value.to_string()));
    let response = app
        .clone()
        .oneshot(request.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let text = String::from_utf8(
        to_bytes(response.into_body(), 1024 * 1024)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    (status, text)
}

fn fingerprint_hex(value: &[u8; 32]) -> String {
    use std::fmt::Write as _;
    let mut encoded = String::with_capacity(64);
    for byte in value {
        write!(encoded, "{byte:02x}").expect("writing to String");
    }
    encoded
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL 18 /tor_ci"]
async fn s023_queue_http_worker_status_and_cancel_are_owner_scoped() {
    let url = std::env::var("TEST_DATABASE_URL").expect("TEST_DATABASE_URL");
    assert!(url.ends_with("/tor_ci"), "no production database");
    let catalog = PgCatalog::connect(&url).await.unwrap();
    let pool = catalog.pool();
    PgImportJobs::new(pool.clone()).probe().await.unwrap();
    let accounts = PgAccounts::from_pool(pool.clone());
    let authoring = PgAuthoring::new(pool.clone());
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let password = hash_password("S023QueueIntegration2026").unwrap();
    let owner_token = generate_session_token();
    let stranger_token = generate_session_token();
    let csrf = generate_session_token();
    let owner = accounts
        .register_with_session(
            &format!("s023queue-{nonce}@tor-ci.example"),
            "Queue owner",
            &password,
            &session_token_digest(&owner_token),
            NonZeroU32::new(3600).unwrap(),
        )
        .await
        .unwrap();
    let stranger = accounts
        .register_with_session(
            &format!("s023stranger-{nonce}@tor-ci.example"),
            "Stranger",
            &password,
            &session_token_digest(&stranger_token),
            NonZeroU32::new(3600).unwrap(),
        )
        .await
        .unwrap();
    let book = new_book(
        &format!("tor-ci:s023-queue:{nonce}"),
        "ru",
        "Фоновый импорт",
        &"q".repeat(43),
    )
    .unwrap();
    assert_eq!(
        book_creation_fixture::sql(
            &url,
            &format!("UPDATE users SET can_create_books=true WHERE id={owner} RETURNING id"),
        ),
        owner.to_string()
    );
    let book_id = authoring.create_owned_book(owner, &book).await.unwrap();
    let store = MemoryStore::default();
    // Run the real late-bound Axum/RIL instrumentation around this queue.
    let app = tor_web::instrument_additional_routes(tor_web::chapter_import_queue_http::router(
        accounts,
        false,
        ORIGIN.to_owned(),
        Arc::new(store.clone()),
    ));
    let owner_cookie = format!("tor-dev-session={owner_token}; tor-dev-csrf={csrf}");
    let stranger_cookie = format!("tor-dev-session={stranger_token}; tor-dev-csrf={csrf}");

    let cancelled_text = "Глава 1: Отмена\nТекст";
    let cancelled_chapters = parse_text("cancel.txt", cancelled_text).unwrap();
    let cancelled_fp = fingerprint(book_id, &cancelled_chapters);
    let cancelled_key = generate_session_token();
    let cancelled_payload = json!({
        "filename":"cancel.txt",
        "text":cancelled_text,
        "csrf_token":csrf,
        "command_key":cancelled_key,
        "fingerprint":fingerprint_hex(&cancelled_fp),
    });
    let queue_path = format!("/me/books/{book_id}/chapters/import-queue");
    let mut bad_payload = cancelled_payload.clone();
    bad_payload["csrf_token"] = json!("invalid-token");
    let rejected = call(&app, &queue_path, "POST", &owner_cookie, Some(bad_payload)).await;
    assert_eq!(rejected.0, StatusCode::FORBIDDEN);
    assert!(
        store.0.lock().await.is_empty(),
        "CSRF failure must not write S3"
    );

    let first = call(
        &app,
        &queue_path,
        "POST",
        &owner_cookie,
        Some(cancelled_payload.clone()),
    )
    .await;
    assert_eq!(first.0, StatusCode::OK, "{}", first.1);
    let first_json: Value = serde_json::from_str(&first.1).unwrap();
    let first_job = first_json["job_id"].as_i64().unwrap();

    // Replaying the exact command returns the same durable job, not a second one.
    let queued = call(
        &app,
        &queue_path,
        "POST",
        &owner_cookie,
        Some(cancelled_payload.clone()),
    )
    .await;
    assert_eq!(queued.0, StatusCode::OK, "{}", queued.1);
    let queued_json: Value = serde_json::from_str(&queued.1).unwrap();
    let cancelled_job = queued_json["job_id"].as_i64().unwrap();
    assert_eq!(cancelled_job, first_job);
    assert_eq!(queued_json["status"], "queued");

    // A busy-book enqueue is rejected before its S3 PUT. A deterministic
    // object staged by another concurrent request must still be preserved:
    // rejecting this request cannot prove that object is unreferenced.
    let conflict_text = "Глава 2: Конфликт\nТекст конфликта";
    let conflict_chapters = parse_text("conflict.txt", conflict_text).unwrap();
    let conflict_fp = fingerprint(book_id, &conflict_chapters);
    let conflict_command = generate_session_token();
    let conflict_key = format!("staging/chapters/{owner}/{book_id}/{conflict_command}");
    let conflict_hash: [u8; 32] = Sha256::digest(conflict_text.as_bytes()).into();
    store
        .put_verified(&conflict_key, conflict_text.as_bytes(), &conflict_hash)
        .await
        .unwrap();
    let conflict_response = call(
        &app,
        &queue_path,
        "POST",
        &owner_cookie,
        Some(json!({
            "filename":"conflict.txt",
            "text":conflict_text,
            "csrf_token":csrf,
            "command_key":conflict_command,
            "fingerprint":fingerprint_hex(&conflict_fp),
        })),
    )
    .await;
    assert_eq!(conflict_response.0, StatusCode::CONFLICT);
    assert!(
        store.0.lock().await.contains_key(&conflict_key),
        "a conflicting enqueue must not delete an object that may be referenced"
    );

    let status_path = format!("/me/books/{book_id}/chapters/import-jobs/{cancelled_job}");
    assert_eq!(
        call(&app, &status_path, "GET", &stranger_cookie, None)
            .await
            .0,
        StatusCode::NOT_FOUND,
        "another account cannot observe a private job"
    );
    let latest = call(
        &app,
        &format!("/me/books/{book_id}/chapters/import-jobs/latest"),
        "GET",
        &owner_cookie,
        None,
    )
    .await;
    assert_eq!(latest.0, StatusCode::OK);
    assert_eq!(
        serde_json::from_str::<Value>(&latest.1).unwrap()["job_id"],
        cancelled_job
    );
    let cancel_path = format!("/me/books/{book_id}/chapters/import-jobs/{cancelled_job}/cancel");
    let bad_cancel = call(
        &app,
        &cancel_path,
        "POST",
        &owner_cookie,
        Some(json!({"csrf_token":"invalid-token"})),
    )
    .await;
    assert_eq!(bad_cancel.0, StatusCode::FORBIDDEN);
    assert_eq!(
        serde_json::from_str::<Value>(
            &call(&app, &status_path, "GET", &owner_cookie, None).await.1
        )
        .unwrap()["status"],
        "queued",
        "invalid CSRF must not cancel the job"
    );
    let cancelled = call(
        &app,
        &cancel_path,
        "POST",
        &owner_cookie,
        Some(json!({"csrf_token":csrf})),
    )
    .await;
    assert_eq!(cancelled.0, StatusCode::OK);
    assert_eq!(
        serde_json::from_str::<Value>(&cancelled.1).unwrap()["cancelled"],
        true
    );
    assert_eq!(
        serde_json::from_str::<Value>(
            &call(&app, &status_path, "GET", &owner_cookie, None).await.1
        )
        .unwrap()["status"],
        "cancelled"
    );
    assert!(
        !store.0.lock().await.contains_key(&format!(
            "staging/chapters/{owner}/{book_id}/{cancelled_key}"
        )),
        "cancelling a known job deletes only its own source"
    );
    assert!(
        store.0.lock().await.contains_key(&conflict_key),
        "cancelling another job must not remove an unreferenced conflict object"
    );
    store.delete(&conflict_key).await.unwrap();

    // A second, reviewed batch is processed by the real worker against the
    // fake S3 port. The job and every chapter become successful together.
    let text = "Глава 1: Готово\nСодержимое";
    let chapters = parse_text("approved.md", text).unwrap();
    let approved = fingerprint(book_id, &chapters);
    let command_key = generate_session_token();
    let payload = json!({
        "filename":"approved.md",
        "text":text,
        "csrf_token":csrf,
        "command_key":command_key,
        "fingerprint":fingerprint_hex(&approved),
    });
    let response = call(&app, &queue_path, "POST", &owner_cookie, Some(payload)).await;
    assert_eq!(response.0, StatusCode::OK, "{}", response.1);
    let job_id = serde_json::from_str::<Value>(&response.1).unwrap()["job_id"]
        .as_i64()
        .unwrap();
    let worker = ChapterImportWorker::new(&catalog, Arc::new(store.clone()));
    assert_eq!(
        worker.run_one().await.unwrap(),
        ChapterImportWorkerResult::Completed
    );
    let status_path = format!("/me/books/{book_id}/chapters/import-jobs/{job_id}");
    let final_status = call(&app, &status_path, "GET", &owner_cookie, None).await;
    assert_eq!(final_status.0, StatusCode::OK);
    let status_json: Value = serde_json::from_str(&final_status.1).unwrap();
    assert_eq!(status_json["status"], "succeeded");
    assert_eq!(status_json["saved_count"], 1);
    assert_eq!(status_json["book_url"], format!("/books/{book_id}"));
    assert_eq!(
        authoring
            .list_owned_chapters(owner, book_id)
            .await
            .unwrap()
            .len(),
        1
    );
    assert!(
        store.0.lock().await.is_empty(),
        "completed and cancelled source objects are cleaned up"
    );

    // A real authorized HTTP POST carries a server-issued RIL trace ID into
    // the durable PostgreSQL command. Ignore a forged x-request-id from the
    // client and prove the response parent equals the claimed job's parent.
    let causal_text = "Глава 2: Трасса\nСодержимое для проверки";
    let causal_chapters = parse_text("trace.md", causal_text).unwrap();
    let causal_fingerprint = fingerprint(book_id, &causal_chapters);
    let causal_hash: [u8; 32] = Sha256::digest(causal_text.as_bytes()).into();
    let causal_command = generate_session_token();
    let source_key = format!("staging/chapters/{owner}/{book_id}/{causal_command}");
    let causal_payload = json!({
        "filename": "trace.md",
        "text": causal_text,
        "csrf_token": csrf,
        "command_key": causal_command,
        "fingerprint": fingerprint_hex(&causal_fingerprint),
    });
    let http_response = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(queue_path.as_str())
                .method("POST")
                .header(header::COOKIE, owner_cookie.as_str())
                .header(header::ORIGIN, ORIGIN)
                .header(header::CONTENT_TYPE, "application/json")
                .header("x-request-id", "CLIENT-FORGED-TRACE")
                .body(Body::from(causal_payload.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(http_response.status(), StatusCode::OK);
    let issued = http_response
        .headers()
        .get("x-request-id")
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    assert_ne!(issued, "CLIENT-FORGED-TRACE");
    let parent = u128::from_str_radix(&issued, 16).unwrap();
    assert_eq!(
        http_response
            .extensions()
            .get::<tor_observability::services::trace::RequestTrace>()
            .unwrap()
            .trace_id,
        parent
    );
    let causal_response: Value = serde_json::from_slice(
        &to_bytes(http_response.into_body(), 1024 * 1024)
            .await
            .unwrap(),
    )
    .unwrap();
    let causal_job = causal_response["job_id"].as_i64().unwrap();
    let jobs = PgImportJobs::new(pool.clone());
    let http_replay = call(
        &app,
        &queue_path,
        "POST",
        &owner_cookie,
        Some(causal_payload),
    )
    .await;
    assert_eq!(http_replay.0, StatusCode::OK);
    assert_eq!(
        serde_json::from_str::<Value>(&http_replay.1).unwrap()["job_id"],
        causal_job
    );
    let (replayed_job, new_job) = jobs
        .enqueue_verified_traced(
            owner,
            book_id,
            &causal_command,
            &source_key,
            "trace.md",
            &causal_hash,
            causal_text.len() as i64,
            &causal_fingerprint,
            1,
            Some(parent + 1),
        )
        .await
        .unwrap();
    assert!(!new_job, "replay must not be a newly linked root");
    assert_eq!(replayed_job, causal_job);
    let age_fixture = format!(
        "UPDATE chapter_import_jobs SET created_at=now()-interval '1 hour' WHERE id={causal_job}"
    );
    let aged = std::process::Command::new("psql")
        .arg(&url)
        .args(["-X", "-q", "-v", "ON_ERROR_STOP=1", "-c", &age_fixture])
        .status()
        .unwrap();
    assert!(aged.success(), "failed to age the isolated job");
    let wait = jobs
        .diagnostic_oldest_queued_age_seconds()
        .await
        .unwrap()
        .unwrap();
    assert!(wait >= 3600, "queued import age was {wait} s");

    let claimed = jobs.claim_next().await.unwrap().unwrap();
    assert_eq!(
        jobs.diagnostic_oldest_queued_age_seconds().await.unwrap(),
        None,
        "an executing import is outside the waiting queue",
    );
    assert_eq!(claimed.job_id, causal_job);
    assert_eq!(claimed.parent_trace_id, Some(parent));
    assert_eq!(claimed.attempts, 1);
    assert!(jobs
        .fail_if_current(causal_job, claimed.epoch, false, "test_probe")
        .await
        .unwrap());
    store.delete(&source_key).await.unwrap();

    // A fresh traced job follows the real worker path, not just a direct claim.
    // The first job's failed epoch cannot publish or delete this new source.
    let worker_command = generate_session_token();
    let worker_key = format!("staging/chapters/{owner}/{book_id}/{worker_command}");
    store
        .put_verified(&worker_key, causal_text.as_bytes(), &causal_hash)
        .await
        .unwrap();
    let (worker_job, created) = jobs
        .enqueue_verified_traced(
            owner,
            book_id,
            &worker_command,
            &worker_key,
            "trace.md",
            &causal_hash,
            causal_text.len() as i64,
            &causal_fingerprint,
            1,
            Some(parent),
        )
        .await
        .unwrap();
    assert!(created);
    assert_eq!(
        worker.run_one().await.unwrap(),
        ChapterImportWorkerResult::Completed
    );
    let finished = jobs
        .status_for_owner(owner, book_id, worker_job)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(finished.status, "succeeded");
    assert!(store.0.lock().await.is_empty());
    assert_eq!(
        authoring
            .list_owned_chapters(owner, book_id)
            .await
            .unwrap()
            .len(),
        2
    );

    assert_eq!(
        book_creation_fixture::sql(
            &url,
            &format!(
                "WITH approved AS (
                     INSERT INTO book_registration_decisions
                         (book_id,reviewer_user_id,outcome,expected_visibility_revision,resulting_visibility_revision)
                     SELECT id,{stranger},'approved',visibility_status_revision,visibility_status_revision+1
                     FROM books WHERE id={book_id} AND visibility_status='pending_moderation'
                     RETURNING id,book_id,resulting_visibility_revision
                 )
                 UPDATE books b SET visibility_status='active',
                     visibility_status_revision=approved.resulting_visibility_revision,
                     registration_approval_decision_id=approved.id
                 FROM approved WHERE b.id=approved.book_id RETURNING b.visibility"
            ),
        ),
        "public"
    );
    // A conflicting number must fail before staging, even on a public book.
    let published_text = "Глава 2: Занятый номер\nЭта глава не должна замениться";
    let published_chapters = parse_text("published.txt", published_text).unwrap();
    let published_fp = fingerprint_for_mode(
        ChapterImportMode::PublishedAppend,
        book_id,
        &published_chapters,
    );
    let published_response = call(
        &app,
        &queue_path,
        "POST",
        &owner_cookie,
        Some(json!({
            "filename": "published.txt",
            "text": published_text,
            "csrf_token": csrf,
            "command_key": generate_session_token(),
            "fingerprint": fingerprint_hex(&published_fp),
        })),
    )
    .await;
    assert_eq!(
        published_response.0,
        StatusCode::CONFLICT,
        "an append cannot replace a published chapter"
    );
    assert!(
        store.0.lock().await.is_empty(),
        "the range check must precede private S3 staging"
    );
    assert_eq!(
        authoring
            .list_owned_chapters(owner, book_id)
            .await
            .unwrap()
            .len(),
        2,
        "a rejected range must not add any chapters"
    );

    let continuation = "Глава 3: После публикации\nНовая глава";
    let chapters = parse_text("published.txt", continuation).unwrap();
    let payload = json!({
        "filename": "published.txt",
        "text": continuation,
        "csrf_token": csrf,
        "command_key": generate_session_token(),
        "fingerprint": fingerprint_hex(&fingerprint_for_mode(ChapterImportMode::PublishedAppend, book_id, &chapters)),
    });
    let mut stale = payload.clone();
    stale["fingerprint"] = json!(fingerprint_hex(&fingerprint(book_id, &chapters)));
    assert_eq!(
        call(&app, &queue_path, "POST", &owner_cookie, Some(stale))
            .await
            .0,
        StatusCode::CONFLICT
    );
    assert!(store.0.lock().await.is_empty());
    let (status, response) = call(
        &app,
        &queue_path,
        "POST",
        &owner_cookie,
        Some(payload.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let job = serde_json::from_str::<Value>(&response).unwrap()["job_id"]
        .as_i64()
        .unwrap();
    assert_eq!(
        worker.run_one().await.unwrap(),
        ChapterImportWorkerResult::Completed
    );
    let (status, replay) = call(&app, &queue_path, "POST", &owner_cookie, Some(payload)).await;
    assert_eq!(status, StatusCode::OK);
    let replay: Value = serde_json::from_str(&replay).unwrap();
    assert_eq!(replay["job_id"], job);
    assert_eq!(replay["status"], "succeeded");
    let chapters = authoring.list_owned_chapters(owner, book_id).await.unwrap();
    assert_eq!(
        chapters
            .iter()
            .map(|chapter| (chapter.number, chapter.published))
            .collect::<Vec<_>>(),
        [(1, true), (2, true), (3, false)]
    );
    assert!(store.0.lock().await.is_empty());

    let source = "Глава 4: Немедленно\nДоступная глава";
    let chapters = parse_text("now.txt", source).unwrap();
    let immediate = json!({
        "filename": "now.txt",
        "text": source,
        "csrf_token": csrf,
        "command_key": generate_session_token(),
        "publish_now": true,
        "fingerprint": fingerprint_hex(&fingerprint_for_mode(ChapterImportMode::ImmediateAppend, book_id, &chapters)),
    });
    let mut changed = immediate.clone();
    changed["publish_now"] = json!(false);
    assert_eq!(
        call(&app, &queue_path, "POST", &owner_cookie, Some(changed))
            .await
            .0,
        StatusCode::CONFLICT
    );
    assert!(store.0.lock().await.is_empty());
    assert_eq!(
        call(
            &app,
            &queue_path,
            "POST",
            &owner_cookie,
            Some(immediate.clone())
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        worker.run_one().await.unwrap(),
        ChapterImportWorkerResult::Completed
    );
    let (status, replay) = call(&app, &queue_path, "POST", &owner_cookie, Some(immediate)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        serde_json::from_str::<Value>(&replay).unwrap()["status"],
        "succeeded"
    );
    let chapters = authoring.list_owned_chapters(owner, book_id).await.unwrap();
    assert_eq!(
        chapters
            .iter()
            .map(|chapter| (chapter.number, chapter.published))
            .collect::<Vec<_>>(),
        [(1, true), (2, true), (3, false), (4, true)]
    );
    assert!(store.0.lock().await.is_empty());
    structured_parts::round_trip(&pool, &authoring, &worker, &store, owner, book_id).await;
    structured_parts::cancelled_parts(
        &pool,
        &app,
        &worker,
        &store,
        owner,
        book_id,
        &owner_cookie,
        &stranger_cookie,
        &csrf,
    )
    .await;
    upload_admission::exercise(
        &pool,
        &app,
        &worker,
        &store,
        owner,
        book_id,
        &owner_cookie,
        &stranger_cookie,
        &csrf,
    )
    .await;
    pool.close().await;
}
