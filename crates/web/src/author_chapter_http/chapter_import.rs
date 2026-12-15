//! Owner-only chapter TXT/Markdown/DOCX/ZIP import. Preview has no writes.
//! Confirm writes one atomic batch; public-book imports create private drafts.
use super::{deny, session_actor, AuthorChapterState};
use crate::{auth_cookies::private_response, author_chapter_pages};
use axum::{
    extract::{FromRequest, Json, Path, Request, State},
    http::{HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Redirect, Response},
};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use serde::{Deserialize, Serialize};
use std::fmt::Write;
use tor_accounts::services::security::generate_session_token;
use tor_books::services::{
    authoring::AuthorError,
    chapter_file_import::{
        fingerprint_for_mode, is_append_after, parse_text, ChapterImportMode, ImportError,
        ImportedChapter,
    },
    docx_import::{extract_docx_text, valid_docx_filename, MAX_DOCX_BYTES},
    zip_import::{extract_zip_text, valid_zip_filename, MAX_ZIP_BYTES},
};

#[derive(Deserialize)]
pub(super) struct ImportInput {
    filename: String,
    text: String,
    #[serde(default)]
    file_base64: Option<String>,
    #[serde(default)]
    archive_encoding: Option<String>,
    csrf_token: String,
    #[serde(default)]
    command_key: Option<String>,
    #[serde(default)]
    fingerprint: Option<String>,
}

#[derive(Serialize)]
struct ChapterPreview {
    number: i32,
    title: String,
    characters: usize,
    excerpt: String,
}

#[derive(Serialize)]
struct PreviewResponse {
    fingerprint: String,
    count: usize,
    chapters: Vec<ChapterPreview>,
    #[serde(skip_serializing_if = "Option::is_none")]
    extracted_text: Option<String>,
}

#[derive(Serialize)]
struct ConfirmResponse {
    saved: usize,
    book_url: String,
}

#[derive(Serialize)]
struct ErrorResponse {
    error: &'static str,
}

/// A DOCX is decoded only on the authorized preview. Confirmation always
/// re-parses extracted UTF-8 text under the existing book-bound fingerprint.
fn preview_source(
    input: &ImportInput,
) -> Result<(Vec<ImportedChapter>, Option<String>), ImportError> {
    if let Some(encoded) = input.file_base64.as_deref() {
        let is_docx = valid_docx_filename(&input.filename);
        let is_zip = valid_zip_filename(&input.filename);
        if !input.text.is_empty() || !(is_docx || is_zip) {
            return Err(ImportError::InvalidFilename);
        }
        let max_bytes = if is_zip {
            MAX_ZIP_BYTES
        } else {
            MAX_DOCX_BYTES
        };
        if encoded.len() > max_bytes.div_ceil(3) * 4 {
            return Err(ImportError::TooLarge);
        }
        let bytes = BASE64
            .decode(encoded)
            .map_err(|_| ImportError::InvalidArchive)?;
        let extracted = if is_zip {
            extract_zip_text(&bytes, input.archive_encoding.as_deref().unwrap_or("utf-8"))?
        } else {
            extract_docx_text(&bytes)?
        };
        let chapters = parse_text("extracted.txt", &extracted)?;
        Ok((chapters, Some(extracted)))
    } else {
        if valid_docx_filename(&input.filename) || valid_zip_filename(&input.filename) {
            return Err(ImportError::InvalidArchive);
        }
        Ok((parse_text(&input.filename, &input.text)?, None))
    }
}

fn digest_hex(mode: ChapterImportMode, book_id: i64, chapters: &[ImportedChapter]) -> String {
    let mut hex = String::with_capacity(64);
    for byte in fingerprint_for_mode(mode, book_id, chapters) {
        write!(&mut hex, "{byte:02x}").expect("write String");
    }
    hex
}

fn fail(status: StatusCode, message: &'static str) -> Response {
    private_response((status, Json(ErrorResponse { error: message })), &[])
}

fn database_unavailable() -> Response {
    fail(
        StatusCode::SERVICE_UNAVAILABLE,
        "Импорт временно недоступен. Повторите с тем же файлом; ключ подтверждения менять не нужно.",
    )
}

// Static diagnostic labels and timings only; never identifiers, input,
// database error text or credentials. The public 503 response is unchanged.
fn preview_database_unavailable(stage: &'static str, started: std::time::Instant) -> Response {
    tracing::debug!(
        target: "tor::author_import_db",
        stage,
        elapsed_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
        "import preview database unavailable"
    );
    database_unavailable()
}

fn import_error(error: ImportError) -> Response {
    let (code, message) = match error {
        ImportError::InvalidFilename => (
            StatusCode::UNPROCESSABLE_ENTITY,
            "Поддерживаются только безопасные файлы TXT, MD, DOCX и ZIP.",
        ),
        ImportError::InvalidEncoding => (
            StatusCode::UNPROCESSABLE_ENTITY,
            "Ошибка кодировки: требуется UTF-8 без повреждённых символов.",
        ),
        ImportError::TooLarge | ImportError::TooManyChapters => (
            StatusCode::PAYLOAD_TOO_LARGE,
            "Файл, глава или количество глав превышают допустимый размер.",
        ),
        ImportError::InvalidArchive => (
            StatusCode::UNPROCESSABLE_ENTITY,
            "DOCX или ZIP повреждён, содержит недопустимые файлы или опасные элементы.",
        ),
        ImportError::DuplicateNumber => (
            StatusCode::UNPROCESSABLE_ENTITY,
            "Повторяется номер главы. Исправьте файл и загрузите ещё раз.",
        ),
        ImportError::MissingTitle => (
            StatusCode::UNPROCESSABLE_ENTITY,
            "У главы отсутствует название после номера.",
        ),
        ImportError::EmptyBody => (
            StatusCode::UNPROCESSABLE_ENTITY,
            "Обнаружена глава без текста.",
        ),
        ImportError::UnexpectedPreamble => (
            StatusCode::UNPROCESSABLE_ENTITY,
            "До первой главы найден текст, который нельзя терять при импорте.",
        ),
        _ => (
            StatusCode::UNPROCESSABLE_ENTITY,
            "Не удалось найти корректные главы с номерами и названиями.",
        ),
    };
    fail(code, message)
}

pub(super) async fn page(
    State(state): State<AuthorChapterState>,
    Path(id): Path<i64>,
    headers: HeaderMap,
) -> Response {
    // The handler explicitly repeats both guards for static RIL governance.
    let actor = match session_actor(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return private_response(Redirect::to("/login"), &[]),
        Err(status) => return deny(status),
    };
    match state.authoring.owned_book(actor, id).await {
        Ok(Some(_)) => (),
        Ok(None) => return deny(StatusCode::NOT_FOUND),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    }
    let published = match state.authoring.owned_book_is_public(actor, id).await {
        Ok(value) => value,
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
    let key = generate_session_token();
    let page = if published {
        author_chapter_pages::import_chapters_for_book(id, &csrf, &key, true)
    } else {
        author_chapter_pages::import_chapters(id, &csrf, &key)
    };
    let mut response = private_response(page, &cookies);
    // Script is an external, static, same-origin file; no inline JavaScript.
    response.headers_mut().insert(
        "content-security-policy",
        HeaderValue::from_static(
            "default-src 'none'; script-src 'self'; connect-src 'self'; style-src 'self'; img-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'",
        ),
    );
    response
}

// This admission stage deliberately has no database dependency.
async fn admit_preview<'a>(
    gate: &'a tokio::sync::Semaphore,
    cookies: &crate::auth_cookies::CookiePolicy,
    headers: &HeaderMap,
    request: Request,
) -> Result<(tokio::sync::SemaphorePermit<'a>, ImportInput), Box<Response>> {
    if !cookies.same_origin(headers) {
        return Err(Box::new(deny(StatusCode::FORBIDDEN)));
    }
    // Reject excess requests before collecting and decoding a large JSON body.
    // The permit grants no authority; all admitted requests still check CSRF,
    // the live session, ownership and publication state before CPU work.
    let Ok(admission) = gate.try_acquire() else {
        return Err(Box::new(fail(
            StatusCode::TOO_MANY_REQUESTS,
            "Обработка файлов занята. Повторите запрос.",
        )));
    };
    // Preserve the router's existing body-size and JSON extractor semantics.
    // A slow upload must not retain one of the admission permits indefinitely.
    let Json(input) = match tokio::time::timeout(
        std::time::Duration::from_secs(10),
        Json::<ImportInput>::from_request(request, &()),
    )
    .await
    {
        Ok(Ok(input)) => input,
        Ok(Err(rejection)) => {
            return Err(Box::new(private_response(rejection.into_response(), &[])))
        }
        Err(_) => return Err(Box::new(deny(StatusCode::REQUEST_TIMEOUT))),
    };
    Ok((admission, input))
}

pub(super) async fn preview(
    State(state): State<AuthorChapterState>,
    Path(id): Path<i64>,
    headers: HeaderMap,
    request: Request,
) -> Response {
    let (admission, input) = match admit_preview(
        &state.preview_db_admission,
        &state.cookies,
        &headers,
        request,
    )
    .await
    {
        Ok(value) => value,
        Err(response) => return *response,
    };
    if !state.cookies.same_origin(&headers)
        || !state.cookies.valid_csrf(&headers, &input.csrf_token)
    {
        return deny(StatusCode::FORBIDDEN);
    }
    // Reject absent or malformed session cookies without using DB capacity.
    if state.cookies.session_token(&headers).is_none() {
        return deny(StatusCode::UNAUTHORIZED);
    }
    // The ownership proof is actor-bound and rechecked on each request.
    let started = std::time::Instant::now();
    let actor = match session_actor(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(StatusCode::SERVICE_UNAVAILABLE) => {
            return preview_database_unavailable("session", started)
        }
        Err(status) => return deny(status),
    };
    let started = std::time::Instant::now();
    match state.authoring.owned_book(actor, id).await {
        Ok(Some(_)) => (),
        Ok(None) => return deny(StatusCode::NOT_FOUND),
        Err(_) => return preview_database_unavailable("owned_book", started),
    }
    let started = std::time::Instant::now();
    let mode = match state.authoring.owned_book_is_public(actor, id).await {
        Ok(false) => ChapterImportMode::DraftBook,
        Ok(true) => ChapterImportMode::PublishedAppend,
        Err(AuthorError::Missing) => return deny(StatusCode::NOT_FOUND),
        Err(_) => return preview_database_unavailable("publication_state", started),
    };
    let last = if mode == ChapterImportMode::PublishedAppend {
        let started = std::time::Instant::now();
        match state.authoring.public_append_last_number(actor, id).await {
            Ok(value) => Some(value),
            Err(AuthorError::Missing) => return deny(StatusCode::NOT_FOUND),
            Err(_) => return preview_database_unavailable("append_last_number", started),
        }
    } else {
        None
    };
    // Do not hold request/DB admission across the independent CPU executor.
    drop(admission);
    // The archive decoder, XML parser and chapter fingerprint are CPU-bound.
    // Keep them away from the HTTP runtime with a bounded, cancellation-safe
    // blocking executor. Authorization is always checked before scheduling.
    let preview = crate::cpu_work::run(move || {
        let (chapters, extracted_text) = preview_source(&input)?;
        let cards = chapters
            .iter()
            .map(|chapter| ChapterPreview {
                number: chapter.number,
                title: chapter.title.clone(),
                characters: chapter.body.chars().count(),
                excerpt: chapter.body.chars().take(160).collect(),
            })
            .collect();
        let append_valid = last.is_none_or(|number| is_append_after(number, &chapters));
        Ok::<_, ImportError>((
            PreviewResponse {
                fingerprint: digest_hex(mode, id, &chapters),
                count: chapters.len(),
                chapters: cards,
                extracted_text,
            },
            append_valid,
        ))
    })
    .await;
    match preview {
        Ok(Ok((data, true))) => private_response(Json(data), &[]),
        Ok(Ok((_, false))) => fail(
            StatusCode::CONFLICT,
            "Новые номера должны идти после всех сохранённых глав по возрастанию.",
        ),
        Ok(Err(error)) => import_error(error),
        Err(crate::cpu_work::CpuWorkError::Busy) => fail(
            StatusCode::TOO_MANY_REQUESTS,
            "Обработка файлов занята. Повторите запрос.",
        ),
        Err(crate::cpu_work::CpuWorkError::Unavailable) => fail(
            StatusCode::SERVICE_UNAVAILABLE,
            "Обработка файлов недоступна.",
        ),
    }
}

pub(super) async fn confirm(
    State(state): State<AuthorChapterState>,
    Path(id): Path<i64>,
    headers: HeaderMap,
    Json(input): Json<ImportInput>,
) -> Response {
    if !state.cookies.same_origin(&headers)
        || !state.cookies.valid_csrf(&headers, &input.csrf_token)
    {
        return deny(StatusCode::FORBIDDEN);
    }
    // A confirmation cannot be forged for another book or another user.
    let actor = match session_actor(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(StatusCode::SERVICE_UNAVAILABLE) => return database_unavailable(),
        Err(status) => return deny(status),
    };
    match state.authoring.owned_book(actor, id).await {
        Ok(Some(_)) => (),
        Ok(None) => return deny(StatusCode::NOT_FOUND),
        Err(_) => return database_unavailable(),
    }
    let mode = match state.authoring.owned_book_is_public(actor, id).await {
        Ok(false) => ChapterImportMode::DraftBook,
        Ok(true) => ChapterImportMode::PublishedAppend,
        Err(AuthorError::Missing) => return deny(StatusCode::NOT_FOUND),
        Err(_) => return database_unavailable(),
    };
    if input.file_base64.is_some() {
        return fail(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Сначала проверьте и подтвердите извлечённый текст DOCX или ZIP.",
        );
    }
    let expected_fingerprint = input.fingerprint.clone();
    let Some(key) = input.command_key.clone() else {
        return fail(StatusCode::BAD_REQUEST, "Отсутствует ключ подтверждения.");
    };
    let parsed = crate::cpu_work::run(move || {
        let chapters = parse_text(&input.filename, &input.text)?;
        let actual = digest_hex(mode, id, &chapters);
        Ok::<_, ImportError>((chapters, actual))
    })
    .await;
    let (chapters, actual) = match parsed {
        Ok(Ok(parsed)) => parsed,
        Ok(Err(error)) => return import_error(error),
        Err(crate::cpu_work::CpuWorkError::Busy) => {
            return fail(
                StatusCode::TOO_MANY_REQUESTS,
                "Обработка файлов занята. Повторите запрос.",
            );
        }
        Err(crate::cpu_work::CpuWorkError::Unavailable) => {
            return fail(
                StatusCode::SERVICE_UNAVAILABLE,
                "Обработка файлов недоступна.",
            );
        }
    };
    if expected_fingerprint.as_deref() != Some(actual.as_str()) {
        return fail(
            StatusCode::CONFLICT,
            "Файл изменился после предпросмотра. Проверьте главы заново.",
        );
    }
    let result = if let Some(publisher) = state.free_author.as_ref() {
        match mode {
            ChapterImportMode::DraftBook => {
                publisher.import_batch(actor, id, &key, &chapters).await
            }
            ChapterImportMode::PublishedAppend => {
                publisher
                    .append_public_batch(actor, id, &key, &chapters)
                    .await
            }
        }
    } else if cfg!(feature = "s3-free") {
        Err(AuthorError::Unavailable)
    } else {
        match mode {
            ChapterImportMode::DraftBook => {
                state
                    .authoring
                    .import_draft_chapter_batch(actor, id, &key, &chapters)
                    .await
            }
            ChapterImportMode::PublishedAppend => {
                state
                    .authoring
                    .append_public_chapter_batch(actor, id, &key, &chapters)
                    .await
            }
        }
    };
    match result {
        Ok(saved) => private_response(
            Json(ConfirmResponse {
                saved,
                book_url: format!("/me/books/{id}"),
            }),
            &[],
        ),
        Err(AuthorError::Conflict) => fail(
            StatusCode::CONFLICT,
            "Номер главы занят, порядок или состояние книги изменились. Ничего не сохранено.",
        ),
        Err(AuthorError::Invalid) => fail(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Файл содержит недопустимые номера, названия или текст.",
        ),
        Err(AuthorError::Missing) | Err(AuthorError::Forbidden) => deny(StatusCode::NOT_FOUND),
        Err(AuthorError::Unavailable) => database_unavailable(),
    }
}

#[cfg(test)]
mod admission_tests {
    use super::*;
    use axum::body::Body;
    use tokio::sync::Semaphore;

    #[tokio::test]
    async fn saturated_preview_rejects_before_json_extraction_without_db() {
        let admission = Semaphore::new(1);
        let cookies = crate::auth_cookies::CookiePolicy {
            secure: false,
            origin: "http://127.0.0.1:3098".to_owned(),
        };
        let request = |origin: &str, body: &'static str| {
            Request::builder()
                .header("origin", origin)
                .header("content-type", "application/json")
                .body(Body::from(body))
                .unwrap()
        };
        let permit = admission.try_acquire().unwrap();
        for (origin, expected) in [
            ("https://foreign.example", StatusCode::FORBIDDEN),
            ("http://127.0.0.1:3098", StatusCode::TOO_MANY_REQUESTS),
        ] {
            let request = request(origin, "{");
            let headers = request.headers().clone();
            let response = admit_preview(&admission, &cookies, &headers, request)
                .await
                .err()
                .expect("request must be rejected before JSON decoding");
            assert_eq!(response.status(), expected);
        }
        drop(permit);
        let invalid = request("http://127.0.0.1:3098", "{");
        let headers = invalid.headers().clone();
        let response = admit_preview(&admission, &cookies, &headers, invalid)
            .await
            .err()
            .expect("invalid JSON must still be rejected");
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(admission.available_permits(), 1);

        let valid = request(
            "http://127.0.0.1:3098",
            r#"{"filename":"batch.txt","text":"chapter","csrf_token":"test"}"#,
        );
        let headers = valid.headers().clone();
        let (permit, input) = admit_preview(&admission, &cookies, &headers, valid)
            .await
            .expect("valid JSON receives an admission permit");
        assert_eq!(input.filename, "batch.txt");
        assert_eq!(admission.available_permits(), 0);
        drop(permit);
        assert_eq!(admission.available_permits(), 1);
    }
}
