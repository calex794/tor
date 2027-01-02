//! S023 structured confirmation on the existing owner queue route.
//! No new public storage URL, raw TXT intake or relaxed legacy body limit.
use super::{actor, fail, parse_hex_hash, private_response, QueueResponse, QueueState};
use axum::{
    body::{to_bytes, Bytes},
    extract::{Extension, Request},
    http::{header, HeaderMap, StatusCode},
    response::Response,
    Json,
};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{sync::OnceLock, time::Duration};
use tokio::sync::Semaphore;
use tor_books::services::{
    authoring::valid_command_key, chapter_file_import::structured::read_structured,
};
use tor_imports::{
    domain::{
        structured_source::{part_key, SourceManifest, SourcePart, MAX_PART_BYTES},
        ImportJobsError,
    },
    repositories::uploads::{
        BeginUpload, DiscardLease, PartClaim, PgImportUploads, ReviewedToc, UploadSpec,
    },
    services::{ChapterImportObjectStore, ChapterImportStoreError},
};

const MAX_BEGIN_BYTES: usize = 16 * 1024;
const PART_TIMEOUT: Duration = Duration::from_secs(90);
static UPLOAD_SLOTS: OnceLock<Semaphore> = OnceLock::new();

#[derive(Deserialize)]
pub(super) struct UploadQuery {
    pub(super) upload: Option<String>,
    index: Option<usize>,
}

#[derive(Deserialize)]
struct BeginInput {
    fingerprint: String,
    reviewed_digest: String,
    reviewed_revision: String,
    reviewed_highest: i32,
    public_book: bool,
    reader_visible_book: bool,
    #[serde(default)]
    publish_now: bool,
    parts: Vec<PartInput>,
}

#[derive(Deserialize)]
struct PartInput {
    bytes: u32,
    chapters: u32,
    sha256: String,
}

fn single_header<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let all = headers.get_all(name);
    let mut values = all.iter();
    let value = values.next()?.to_str().ok()?;
    values.next().is_none().then_some(value)
}

fn job_error(error: ImportJobsError) -> Response {
    match error {
        ImportJobsError::Invalid => fail(StatusCode::BAD_REQUEST, "Некорректные данные импорта."),
        ImportJobsError::Conflict => fail(
            StatusCode::CONFLICT,
            "Импорт уже выполняется или оглавление изменилось. Проверьте состояние.",
        ),
        ImportJobsError::Missing => fail(StatusCode::NOT_FOUND, "Загрузка не найдена."),
        ImportJobsError::Unavailable => fail(
            StatusCode::SERVICE_UNAVAILABLE,
            "Импорт временно недоступен.",
        ),
    }
}

fn storage_error(error: ChapterImportStoreError) -> Response {
    match error {
        ChapterImportStoreError::Invalid => fail(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Часть не прошла проверку.",
        ),
        ChapterImportStoreError::Conflict => {
            fail(StatusCode::CONFLICT, "Часть уже содержит другие данные.")
        }
        _ => fail(
            StatusCode::SERVICE_UNAVAILABLE,
            "Закрытое хранилище временно недоступно.",
        ),
    }
}

fn timeout_error() -> Response {
    fail(
        StatusCode::SERVICE_UNAVAILABLE,
        "Запрос не завершён. Повторите с тем же ключом.",
    )
}

async fn body(request: Request, limit: usize) -> Result<Bytes, Response> {
    to_bytes(request.into_body(), limit).await.map_err(|_| {
        fail(
            StatusCode::PAYLOAD_TOO_LARGE,
            "Недопустимый размер запроса.",
        )
    })
}

pub(super) async fn handle(
    state: QueueState,
    book: i64,
    trace: Option<Extension<crate::observability::TraceId>>,
    headers: HeaderMap,
    query: UploadQuery,
    request: Request,
) -> Response {
    if !state.cookies.same_origin(&headers)
        || !single_header(&headers, "x-csrf-token")
            .is_some_and(|csrf| state.cookies.valid_csrf(&headers, csrf))
    {
        return fail(StatusCode::FORBIDDEN, "Проверка запроса не пройдена.");
    }
    let actor_id = match actor(&state, &headers).await {
        Ok(Some(actor_id)) => actor_id,
        Ok(None) => return fail(StatusCode::UNAUTHORIZED, "Требуется войти в аккаунт."),
        Err(status) => return fail(status, "Сервис временно недоступен."),
    };
    let Some(command) = single_header(&headers, "x-import-command") else {
        return fail(StatusCode::BAD_REQUEST, "Некорректный ключ импорта.");
    };
    if book <= 0 || !valid_command_key(command) {
        return fail(StatusCode::BAD_REQUEST, "Некорректный ключ импорта.");
    }
    match state.authoring.owned_book(actor_id, book).await {
        Ok(Some(_)) => {}
        Ok(None) => return fail(StatusCode::NOT_FOUND, "Книга не найдена."),
        Err(_) => return fail(StatusCode::SERVICE_UNAVAILABLE, "База данных недоступна."),
    }
    // Bound owned binary bodies and provider requests across all accounts.
    // The slot is acquired before reading bytes, not after JSON extraction.
    let Ok(_slot) = UPLOAD_SLOTS.get_or_init(|| Semaphore::new(2)).try_acquire() else {
        return fail(
            StatusCode::TOO_MANY_REQUESTS,
            "Загрузка занята. Повторите запрос.",
        );
    };
    let response = tokio::time::timeout(PART_TIMEOUT, async {
        match (query.upload.as_deref(), query.index) {
            (Some("begin"), None) => begin(&state, actor_id, book, command, request).await,
            (Some("abandon"), None) => abandon(&state, actor_id, book, command, request).await,
            (Some("part"), Some(index)) => {
                if single_header(&headers, header::CONTENT_TYPE.as_str())
                    != Some("application/octet-stream")
                {
                    return fail(
                        StatusCode::UNSUPPORTED_MEDIA_TYPE,
                        "Ожидается двоичная часть.",
                    );
                }
                receive_part(&state, actor_id, book, command, index, request).await
            }
            (Some("probe"), None) => {
                if let Err(response) = body(request, 0).await {
                    return response;
                }
                probe(&state, actor_id, book, command).await
            }
            (Some("finish"), None) => {
                if let Err(response) = body(request, 0).await {
                    return response;
                }
                finish(&state, actor_id, book, command, trace).await
            }
            (Some("cancel"), None) => {
                if let Err(response) = body(request, 0).await {
                    return response;
                }
                match state.uploads.claim_discard(actor_id, book, command).await {
                    Ok(lease) => {
                        if discard(&state.uploads, state.storage.as_ref(), &lease).await {
                            private_response(Json(serde_json::json!({"cancelled":true})), &[])
                        } else {
                            timeout_error()
                        }
                    }
                    Err(error) => job_error(error),
                }
            }
            _ => fail(StatusCode::BAD_REQUEST, "Неизвестная операция загрузки."),
        }
    })
    .await;
    response.unwrap_or_else(|_| timeout_error())
}

fn spec(input: BeginInput) -> Option<UploadSpec> {
    let parts = input
        .parts
        .into_iter()
        .map(|part| {
            Some(SourcePart {
                bytes: part.bytes,
                chapters: part.chapters,
                sha256: parse_hex_hash(&part.sha256)?,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(UploadSpec {
        manifest: SourceManifest::new(parts).ok()?,
        fingerprint: parse_hex_hash(&input.fingerprint)?,
        reviewed_digest: parse_hex_hash(&input.reviewed_digest)?,
        reviewed: ReviewedToc {
            revision: input.reviewed_revision.parse().ok()?,
            highest: input.reviewed_highest,
            public_book: input.public_book,
            reader_visible_book: input.reader_visible_book,
        },
        publish_now: input.publish_now,
    })
}

async fn begin(
    state: &QueueState,
    actor: i64,
    book: i64,
    command: &str,
    request: Request,
) -> Response {
    let bytes = match body(request, MAX_BEGIN_BYTES).await {
        Ok(bytes) => bytes,
        Err(response) => return response,
    };
    let Some(spec) = serde_json::from_slice::<BeginInput>(&bytes)
        .ok()
        .and_then(spec)
    else {
        return fail(StatusCode::BAD_REQUEST, "Некорректный манифест импорта.");
    };
    match state.uploads.begin(actor, book, command, &spec).await {
        Ok(BeginUpload::Uploading(progress)) => private_response(
            Json(serde_json::json!({
                "status":"uploading",
                "verified_mask":progress.verified_mask,
                "parts":progress.parts,
            })),
            &[],
        ),
        Ok(BeginUpload::Queued(id)) => queued_response(state, actor, book, id).await,
        Err(error) => job_error(error),
    }
}

async fn abandon(
    state: &QueueState,
    actor: i64,
    book: i64,
    command: &str,
    request: Request,
) -> Response {
    let bytes = match body(request, MAX_BEGIN_BYTES).await {
        Ok(bytes) => bytes,
        Err(response) => return response,
    };
    let Some(spec) = serde_json::from_slice::<BeginInput>(&bytes)
        .ok()
        .and_then(spec)
    else {
        return fail(StatusCode::BAD_REQUEST, "Некорректный манифест импорта.");
    };
    match state
        .uploads
        .abandon_unadmitted(actor, book, command, &spec)
        .await
    {
        Ok(()) => private_response(Json(serde_json::json!({"cancelled":true})), &[]),
        Err(error) => job_error(error),
    }
}

async fn receive_part(
    state: &QueueState,
    actor: i64,
    book: i64,
    command: &str,
    index: usize,
    request: Request,
) -> Response {
    let claim = match state.uploads.claim_part(actor, book, command, index).await {
        Ok(claim) => claim,
        Err(error) => return job_error(error),
    };
    let (descriptor, lease) = match claim {
        PartClaim::Verified(part) => (part, None),
        PartClaim::Acquired(lease) => (lease.part.clone(), Some(lease)),
    };
    let limit = descriptor.bytes as usize;
    let bytes = match body(request, limit.min(MAX_PART_BYTES)).await {
        Ok(bytes) => bytes,
        Err(response) => {
            if let Some(lease) = lease.as_ref() {
                let _ = state.uploads.release_part(lease).await;
            }
            return response;
        }
    };
    let verify_records = lease.is_some();
    let validated = crate::cpu_work::run(move || {
        let actual: [u8; 32] = Sha256::digest(&bytes).into();
        if bytes.len() != limit || actual != descriptor.sha256 {
            return None;
        }
        if verify_records
            && !read_structured(bytes.as_ref())
                .is_ok_and(|rows| rows.len() == descriptor.chapters as usize)
        {
            return None;
        }
        Some((bytes, actual))
    })
    .await;
    let (bytes, hash) = match validated {
        Ok(Some(result)) => result,
        result => {
            if let Some(lease) = lease.as_ref() {
                let _ = state.uploads.release_part(lease).await;
            }
            return match result {
                Ok(None) => fail(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "Размер, хеш или главы части не совпадают.",
                ),
                Err(crate::cpu_work::CpuWorkError::Busy) => {
                    fail(StatusCode::TOO_MANY_REQUESTS, "Проверка занята.")
                }
                _ => timeout_error(),
            };
        }
    };
    if let Some(lease) = lease {
        if let Err(error) = state.storage.put_verified(&lease.key, &bytes, &hash).await {
            // An uncertain PUT may have committed; keep its lease until
            // expiry. Retrying exact immutable bytes is safe.
            return storage_error(error);
        }
        match state.uploads.complete_part(&lease).await {
            Ok(true) => {}
            Ok(false) => return job_error(ImportJobsError::Conflict),
            Err(error) => return job_error(error),
        }
    }
    private_response(
        Json(serde_json::json!({"received":true,"index":index})),
        &[],
    )
}

async fn probe(state: &QueueState, actor: i64, book: i64, command: &str) -> Response {
    use tor_imports::repositories::uploads::UploadInspection;
    let data = match state.uploads.inspect(actor, book, command).await {
        Ok(UploadInspection::Queued(id)) => return queued_response(state, actor, book, id).await,
        Ok(UploadInspection::Uploading(progress)) => serde_json::json!({
            "status":"uploading",
            "verified_mask":progress.verified_mask,
            "parts":progress.parts,
        }),
        Ok(UploadInspection::Missing) => serde_json::json!({"status":"missing"}),
        Ok(UploadInspection::Expired) => serde_json::json!({"status":"expired"}),
        Ok(UploadInspection::Discarding) => serde_json::json!({"status":"discarding"}),
        Ok(UploadInspection::Discarded) => serde_json::json!({"status":"discarded"}),
        Err(error) => return job_error(error),
    };
    private_response(Json(data), &[])
}

async fn queued_response(state: &QueueState, actor: i64, book: i64, id: i64) -> Response {
    match state.jobs.status_for_owner(actor, book, id).await {
        Ok(Some(job)) => private_response(
            Json(QueueResponse {
                job_id: id,
                status: job.status,
                status_url: format!("/me/books/{book}/chapters/import-jobs/{id}"),
            }),
            &[],
        ),
        Ok(None) => job_error(ImportJobsError::Missing),
        Err(error) => job_error(error),
    }
}

async fn finish(
    state: &QueueState,
    actor: i64,
    book: i64,
    command: &str,
    trace: Option<Extension<crate::observability::TraceId>>,
) -> Response {
    match state.uploads.queued_job(actor, book, command).await {
        Ok(Some(id)) => return queued_response(state, actor, book, id).await,
        Ok(None) => {}
        Err(error) => return job_error(error),
    }
    let lease = match state.uploads.claim_finish(actor, book, command).await {
        Ok(lease) => lease,
        Err(error) => return job_error(error),
    };
    let bytes = lease.spec.manifest.encode();
    let hash: [u8; 32] = Sha256::digest(&bytes).into();
    if let Err(error) = state.storage.put_verified(&lease.root, &bytes, &hash).await {
        return storage_error(error);
    }
    let parent = trace.as_ref().map(|Extension(id)| id.0);
    match state.uploads.commit_finish(&lease, parent).await {
        Ok(id) => {
            let mut response = queued_response(state, actor, book, id).await;
            if trace.is_some() && response.status().is_success() {
                response
                    .extensions_mut()
                    .insert(crate::observability::CorrelatedJobEnqueued);
            }
            response
        }
        Err(error) => job_error(error),
    }
}

async fn discard(
    uploads: &PgImportUploads,
    storage: &dyn ChapterImportObjectStore,
    lease: &DiscardLease,
) -> bool {
    for index in 0..lease.parts {
        let Some(key) = part_key(&lease.root, index) else {
            return false;
        };
        if storage.delete(&key).await.is_err() {
            return false;
        }
    }
    if storage.delete(&lease.root).await.is_err() {
        return false;
    }
    matches!(uploads.complete_discard(lease).await, Ok(true))
}

pub(crate) async fn reap_expired_upload(
    uploads: &PgImportUploads,
    storage: &dyn ChapterImportObjectStore,
) {
    // Keep the worker's existing per-cycle budget. A failed cleanup stays
    // fenced and is retried after the lease expires; bucket lifecycle is
    // the final recovery for an uncertain external deletion.
    let _ = tokio::time::timeout(Duration::from_secs(5), async {
        if let Ok(Some(lease)) = uploads.claim_expired().await {
            let _ = discard(uploads, storage, &lease).await;
        }
    })
    .await;
}
