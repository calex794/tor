//! S023 owner-only queue endpoints. No S3 key or object URL leaves this module.
use axum::{
    extract::{DefaultBodyLimit, Extension, FromRequest, Json, Path, Query, Request, State},
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
    routing::{get, post},
    Router,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use tor_accounts::{repositories::PgAccounts, services::security::session_token_digest};
use tor_books::{
    repositories::postgres::PgAuthoring,
    services::{
        authoring::{valid_command_key, AuthorError},
        chapter_file_import::{
            fingerprint_for_mode, is_append_after, parse_text, ChapterImportMode,
        },
    },
};
use tor_imports::{
    domain::{ChapterImportStatus, ImportJobsError},
    repositories::{postgres::PgImportJobs, uploads::PgImportUploads},
    services::{cleanup_terminal_source, ChapterImportObjectStore, ChapterImportStoreError},
};

use crate::auth_cookies::{private_response, CookiePolicy};

mod upload;
pub(crate) use upload::reap_expired_upload;

#[derive(Clone)]
struct QueueState {
    accounts: PgAccounts,
    authoring: PgAuthoring,
    jobs: PgImportJobs,
    uploads: PgImportUploads,
    cookies: CookiePolicy,
    storage: Arc<dyn ChapterImportObjectStore>,
}

#[derive(Deserialize)]
struct QueueInput {
    filename: String,
    text: String,
    csrf_token: String,
    command_key: String,
    fingerprint: String,
    #[serde(default)]
    publish_now: bool,
}

#[derive(Deserialize)]
struct CancelInput {
    csrf_token: String,
}

#[derive(Serialize)]
struct ErrorResponse {
    error: &'static str,
}

#[derive(Serialize)]
struct QueueResponse {
    job_id: i64,
    status: String,
    status_url: String,
}

#[derive(Serialize)]
struct StatusResponse {
    job_id: i64,
    status: String,
    attempts: i32,
    saved_count: i32,
    error_code: Option<String>,
    book_url: Option<String>,
}

#[derive(Serialize)]
struct CancelResponse {
    cancelled: bool,
}

pub fn router(
    accounts: PgAccounts,
    secure: bool,
    origin: String,
    storage: Arc<dyn ChapterImportObjectStore>,
) -> Router {
    let pool = accounts.pool();
    let authoring = PgAuthoring::new(pool.clone());
    let jobs = PgImportJobs::new(pool.clone());
    let uploads = PgImportUploads::new(pool.clone());
    let state = QueueState {
        accounts,
        authoring,
        jobs,
        uploads,
        cookies: CookiePolicy { secure, origin },
        storage,
    };
    Router::new()
        .route("/me/books/{book_id}/chapters/import-queue", post(enqueue))
        .route(
            "/me/books/{book_id}/chapters/import-jobs/latest",
            get(latest),
        )
        .route(
            "/me/books/{book_id}/chapters/import-jobs/{job_id}",
            get(status),
        )
        .route(
            "/me/books/{book_id}/chapters/import-jobs/{job_id}/cancel",
            post(cancel),
        )
        .layer(DefaultBodyLimit::max(2 * 1024 * 1024))
        .with_state(state)
}

async fn actor(state: &QueueState, headers: &HeaderMap) -> Result<Option<i64>, StatusCode> {
    let Some(token) = state.cookies.session_token(headers) else {
        return Ok(None);
    };
    state
        .accounts
        .active_session_user(&session_token_digest(&token))
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)
}

fn fail(status: StatusCode, message: &'static str) -> axum::response::Response {
    private_response((status, Json(ErrorResponse { error: message })), &[])
}

fn parse_hex_hash(value: &str) -> Option<[u8; 32]> {
    if value.len() != 64 {
        return None;
    }
    let mut result = [0_u8; 32];
    for (index, byte) in result.iter_mut().enumerate() {
        let start = index * 2;
        *byte = u8::from_str_radix(value.get(start..start + 2)?, 16).ok()?;
    }
    Some(result)
}

fn status_response(job_id: i64, status: ChapterImportStatus, book_id: i64) -> StatusResponse {
    let succeeded = status.status == "succeeded";
    StatusResponse {
        job_id,
        status: status.status,
        attempts: status.attempts,
        saved_count: status.saved_count,
        error_code: status.error_code,
        book_url: succeeded.then(|| format!("/books/{book_id}")),
    }
}

async fn enqueue(
    State(state): State<QueueState>,
    Path(book_id): Path<i64>,
    trace: Option<Extension<crate::observability::TraceId>>,
    Query(query): Query<upload::UploadQuery>,
    headers: HeaderMap,
    request: Request,
) -> axum::response::Response {
    if query.upload.is_some() {
        // This variant authenticates and claims a bounded upload slot before
        // consuming any binary body. Keep the legacy JSON extractor limit.
        return upload::handle(state, book_id, trace, headers, query, request).await;
    }
    let Json(input) = match Json::<QueueInput>::from_request(request, &state).await {
        Ok(input) => input,
        Err(rejection) => return rejection.into_response(),
    };
    if !state.cookies.same_origin(&headers)
        || !state.cookies.valid_csrf(&headers, &input.csrf_token)
    {
        return fail(StatusCode::FORBIDDEN, "Проверка запроса не пройдена.");
    }
    let actor_id = match actor(&state, &headers).await {
        Ok(Some(actor_id)) => actor_id,
        Ok(None) => return fail(StatusCode::UNAUTHORIZED, "Требуется войти в аккаунт."),
        Err(status) => return fail(status, "Сервис временно недоступен."),
    };
    if book_id <= 0 || !valid_command_key(&input.command_key) {
        return fail(StatusCode::BAD_REQUEST, "Некорректный запрос импорта.");
    }
    match state.authoring.owned_book(actor_id, book_id).await {
        Ok(Some(_)) => {}
        Ok(None) => return fail(StatusCode::NOT_FOUND, "Книга не найдена."),
        Err(_) => return fail(StatusCode::SERVICE_UNAVAILABLE, "База данных недоступна."),
    }
    let published = match state
        .authoring
        .owned_book_is_public(actor_id, book_id)
        .await
    {
        Ok(value) => value,
        Err(AuthorError::Missing) => return fail(StatusCode::NOT_FOUND, "Книга не найдена."),
        Err(_) => return fail(StatusCode::SERVICE_UNAVAILABLE, "База данных недоступна."),
    };
    let mode = ChapterImportMode::for_book(published, input.publish_now);

    // The browser has already shown this exact canonical UTF-8 text to the
    // author. Archives are converted to the same editable text before enqueue.
    // Parsing, fingerprinting and SHA-256 of up to 700 KiB are CPU-bound.
    // Move the owned command into the same bounded executor as preview, after
    // actor, owner and publication checks; do not copy its full text.
    let parsed = crate::cpu_work::run(move || {
        let chapters = parse_text(&input.filename, &input.text)?;
        let approved = fingerprint_for_mode(mode, book_id, &chapters);
        let source_hash: [u8; 32] = Sha256::digest(input.text.as_bytes()).into();
        Ok::<_, tor_books::services::chapter_file_import::ImportError>((
            input,
            chapters,
            approved,
            source_hash,
        ))
    })
    .await;
    let (input, chapters, approved, source_hash) = match parsed {
        Ok(Ok(parsed)) => parsed,
        Ok(Err(_)) => {
            return fail(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Проверьте формат и структуру глав.",
            )
        }
        Err(crate::cpu_work::CpuWorkError::Busy) => {
            return fail(
                StatusCode::TOO_MANY_REQUESTS,
                "Обработка импорта занята. Повторите запрос с тем же ключом.",
            )
        }
        Err(crate::cpu_work::CpuWorkError::Unavailable) => {
            return fail(
                StatusCode::SERVICE_UNAVAILABLE,
                "Обработка импорта недоступна. Повторите запрос с тем же ключом.",
            )
        }
    };
    let Some(expected) = parse_hex_hash(&input.fingerprint) else {
        return fail(
            StatusCode::BAD_REQUEST,
            "Некорректная подпись предпросмотра.",
        );
    };
    if expected != approved {
        return fail(
            StatusCode::CONFLICT,
            "Текст изменился после предпросмотра. Проверьте его заново.",
        );
    }
    let bytes = input.text.as_bytes();
    if bytes.is_empty() || bytes.len() > 700_000 {
        return fail(
            StatusCode::PAYLOAD_TOO_LARGE,
            "Текст превышает допустимый размер.",
        );
    }

    let (Ok(source_bytes), Ok(chapter_count)) =
        (i64::try_from(bytes.len()), i32::try_from(chapters.len()))
    else {
        return fail(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Недопустимые данные импорта.",
        );
    };

    // Replay lookup comes before S3 so a completed retry does not recreate an
    // already-cleaned source object. A reused key with changed content is 409.
    let existing = match state
        .jobs
        .existing_for_command(
            actor_id,
            book_id,
            &input.command_key,
            &input.filename,
            &source_hash,
            source_bytes,
            &approved,
            chapter_count,
        )
        .await
    {
        Ok(existing) => existing,
        Err(ImportJobsError::Conflict) => {
            return fail(
                StatusCode::CONFLICT,
                "Ключ уже использован с другими данными.",
            )
        }
        Err(_) => {
            return fail(
                StatusCode::SERVICE_UNAVAILABLE,
                "Не удалось проверить повтор запроса.",
            )
        }
    };
    if let Some(job_id) = existing {
        return match state.jobs.status_for_owner(actor_id, book_id, job_id).await {
            Ok(Some(job)) => private_response(
                Json(QueueResponse {
                    job_id,
                    status: job.status,
                    status_url: format!("/me/books/{book_id}/chapters/import-jobs/{job_id}"),
                }),
                &[],
            ),
            _ => fail(
                StatusCode::SERVICE_UNAVAILABLE,
                "Не удалось прочитать состояние задания.",
            ),
        };
    }

    // Exact successful retries above must not fail just because their chapter
    // numbers are now occupied. For new jobs, reject stale append previews.
    if published {
        let last = match state
            .authoring
            .public_append_last_number(actor_id, book_id)
            .await
        {
            Ok(value) => value,
            Err(AuthorError::Missing) => return fail(StatusCode::NOT_FOUND, "Книга не найдена."),
            Err(_) => return fail(StatusCode::SERVICE_UNAVAILABLE, "База данных недоступна."),
        };
        if !is_append_after(last, &chapters) {
            return fail(
                StatusCode::CONFLICT,
                "Новые номера должны идти после всех сохранённых глав по возрастанию.",
            );
        }
    }

    // Reject an already-busy book before writing another 700 KB staging object.
    // The database's unique partial index remains the final race guard.
    match state.jobs.latest_active_for_owner(actor_id, book_id).await {
        Ok(Some(_)) => {
            return fail(StatusCode::CONFLICT, "Для книги уже выполняется импорт.");
        }
        Ok(None) => {}
        Err(_) => {
            return fail(
                StatusCode::SERVICE_UNAVAILABLE,
                "Не удалось проверить очередь.",
            );
        }
    }

    let key = format!(
        "staging/chapters/{actor_id}/{book_id}/{}",
        input.command_key
    );
    if let Err(error) = state.storage.put_verified(&key, bytes, &source_hash).await {
        let (code, message) = match error {
            ChapterImportStoreError::Invalid => (
                StatusCode::UNPROCESSABLE_ENTITY,
                "Источник импорта не прошёл проверку.",
            ),
            ChapterImportStoreError::Conflict => (
                StatusCode::CONFLICT,
                "Источник с таким ключом уже содержит другие данные.",
            ),
            ChapterImportStoreError::Corrupt | ChapterImportStoreError::Unavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                "Закрытое хранилище временно недоступно.",
            ),
        };
        return fail(code, message);
    }

    let (job_id, newly_created) = match state
        .jobs
        .enqueue_verified_traced_mode(
            actor_id,
            book_id,
            &input.command_key,
            &key,
            &input.filename,
            &source_hash,
            source_bytes,
            &approved,
            chapter_count,
            trace.as_ref().map(|Extension(id)| id.0),
            published,
        )
        .await
    {
        Ok(outcome) => outcome,
        // Do not delete this deterministic S3 key on an uncertain database
        // outcome: another identical concurrent request may already have
        // committed the job and its worker may be reading the same object.
        // Unreferenced staging objects are removed by private bucket lifecycle.
        Err(ImportJobsError::Conflict) => {
            return fail(
                StatusCode::CONFLICT,
                "Для книги уже выполняется импорт или изменились данные.",
            );
        }
        Err(ImportJobsError::Invalid) => {
            return fail(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Недопустимые данные импорта.",
            );
        }
        Err(_) => {
            return fail(
                StatusCode::SERVICE_UNAVAILABLE,
                "Не удалось поставить импорт в очередь.",
            );
        }
    };
    let mut response = private_response(
        Json(QueueResponse {
            job_id,
            status: "queued".to_owned(),
            status_url: format!("/me/books/{book_id}/chapters/import-jobs/{job_id}"),
        }),
        &[],
    );
    if newly_created && trace.is_some() {
        response
            .extensions_mut()
            .insert(crate::observability::CorrelatedJobEnqueued);
    }
    response
}

async fn latest(
    State(state): State<QueueState>,
    Path(book_id): Path<i64>,
    headers: HeaderMap,
) -> axum::response::Response {
    let actor_id = match actor(&state, &headers).await {
        Ok(Some(actor_id)) => actor_id,
        Ok(None) => return fail(StatusCode::UNAUTHORIZED, "Требуется войти в аккаунт."),
        Err(status) => return fail(status, "Сервис временно недоступен."),
    };
    match state.jobs.latest_active_for_owner(actor_id, book_id).await {
        Ok(Some((job_id, job))) => {
            private_response(Json(status_response(job_id, job, book_id)), &[])
        }
        Ok(None) => fail(StatusCode::NOT_FOUND, "Активное задание не найдено."),
        Err(_) => fail(StatusCode::SERVICE_UNAVAILABLE, "База данных недоступна."),
    }
}

async fn status(
    State(state): State<QueueState>,
    Path((book_id, job_id)): Path<(i64, i64)>,
    headers: HeaderMap,
) -> axum::response::Response {
    let actor_id = match actor(&state, &headers).await {
        Ok(Some(actor_id)) => actor_id,
        Ok(None) => return fail(StatusCode::UNAUTHORIZED, "Требуется войти в аккаунт."),
        Err(status) => return fail(status, "Сервис временно недоступен."),
    };
    match state.jobs.status_for_owner(actor_id, book_id, job_id).await {
        Ok(Some(job)) => private_response(Json(status_response(job_id, job, book_id)), &[]),
        Ok(None) => fail(StatusCode::NOT_FOUND, "Задание не найдено."),
        Err(_) => fail(StatusCode::SERVICE_UNAVAILABLE, "База данных недоступна."),
    }
}

async fn cancel(
    State(state): State<QueueState>,
    Path((book_id, job_id)): Path<(i64, i64)>,
    headers: HeaderMap,
    Json(input): Json<CancelInput>,
) -> axum::response::Response {
    if !state.cookies.same_origin(&headers)
        || !state.cookies.valid_csrf(&headers, &input.csrf_token)
    {
        return fail(StatusCode::FORBIDDEN, "Проверка запроса не пройдена.");
    }
    let actor_id = match actor(&state, &headers).await {
        Ok(Some(actor_id)) => actor_id,
        Ok(None) => return fail(StatusCode::UNAUTHORIZED, "Требуется войти в аккаунт."),
        Err(status) => return fail(status, "Сервис временно недоступен."),
    };
    match state
        .jobs
        .cancel_source_for_owner(actor_id, book_id, job_id)
        .await
    {
        Ok(Some(source)) => {
            cleanup_terminal_source(state.storage.as_ref(), &source, None).await;
            private_response(Json(CancelResponse { cancelled: true }), &[])
        }
        Ok(None) => private_response(Json(CancelResponse { cancelled: false }), &[]),
        Err(_) => fail(
            StatusCode::SERVICE_UNAVAILABLE,
            "Не удалось отменить задание.",
        ),
    }
}
