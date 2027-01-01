//! Owner-only chapter TXT/Markdown/DOCX/ZIP import. Preview has no writes.
//! Confirm writes one atomic batch in the exact approved publication mode.
use super::{deny, session_actor, AuthorChapterState};
use crate::{auth_cookies::private_response, author_chapter_pages};
use axum::{
    extract::{Json, Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode},
    response::{Redirect, Response},
};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use serde::{Deserialize, Serialize};
use std::fmt::Write;
use tor_accounts::services::security::{generate_session_token, session_token_digest};
use tor_books::services::{
    author_toc::ImportTocCursor,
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
    // Older clients omit this field and retain the closed append.
    #[serde(default)]
    publish_now: bool,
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

#[derive(Deserialize)]
pub(super) struct ImportPageQuery {
    view: Option<String>,
    after: Option<String>,
    limit: Option<u16>,
}

// The existing owner-only GET route also serves a private JSON metadata view.
// No new public endpoint, CSRF exception or access policy is introduced.
async fn toc_page(
    state: &AuthorChapterState,
    headers: &HeaderMap,
    actor: i64,
    id: i64,
    query: ImportPageQuery,
) -> Response {
    let Some(token) = state.cookies.session_token(headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    let after = match query.after.as_deref() {
        Some(raw) => match ImportTocCursor::parse(raw) {
            Some(cursor) => Some(cursor),
            None => return deny(StatusCode::BAD_REQUEST),
        },
        None => None,
    };
    match state
        .authoring
        .import_toc_page(
            actor,
            id,
            &session_token_digest(&token),
            after,
            query.limit.unwrap_or(100),
        )
        .await
    {
        Ok(page) => private_response(Json(page), &[]),
        Err(AuthorError::Invalid) => deny(StatusCode::BAD_REQUEST),
        Err(AuthorError::Missing | AuthorError::Forbidden) => deny(StatusCode::NOT_FOUND),
        Err(AuthorError::Conflict) => fail(
            StatusCode::CONFLICT,
            "Оглавление изменилось. Обновите предварительный просмотр.",
        ),
        Err(AuthorError::Unavailable) => deny(StatusCode::SERVICE_UNAVAILABLE),
    }
}

pub(super) async fn page(
    State(state): State<AuthorChapterState>,
    Path(id): Path<i64>,
    Query(query): Query<ImportPageQuery>,
    headers: HeaderMap,
) -> Response {
    // The handler explicitly repeats both guards for static RIL governance.
    let metadata = query.view.as_deref() == Some("toc");
    let local_preview = query.view.as_deref() == Some("local");
    let actor = match session_actor(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) if metadata => return deny(StatusCode::UNAUTHORIZED),
        Ok(None) => return private_response(Redirect::to("/login"), &[]),
        Err(status) => return deny(status),
    };
    match state.authoring.owned_book(actor, id).await {
        Ok(Some(_)) => (),
        Ok(None) => return deny(StatusCode::NOT_FOUND),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    }
    if metadata {
        return toc_page(&state, &headers, actor, id, query).await;
    }
    let published = match state.authoring.owned_book_is_public(actor, id).await {
        Ok(value) => value,
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
    let key = generate_session_token();
    let page = if local_preview {
        author_chapter_pages::import_chapters_local_preview(id, &csrf, &key, published)
    } else if published {
        author_chapter_pages::import_chapters_for_book(id, &csrf, &key, true)
    } else {
        author_chapter_pages::import_chapters(id, &csrf, &key)
    };
    let mut response = private_response(page, &cookies);
    // Script is an external, static, same-origin file; no inline JavaScript.
    response.headers_mut().insert(
        "content-security-policy",
        HeaderValue::from_static(
            "default-src 'none'; script-src 'self'; worker-src 'self'; connect-src 'self'; style-src 'self'; img-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'",
        ),
    );
    response
}

pub(super) async fn preview(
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
        Ok(published) => ChapterImportMode::for_book(published, input.publish_now),
        Err(AuthorError::Missing) => return deny(StatusCode::NOT_FOUND),
        Err(_) => return preview_database_unavailable("publication_state", started),
    };
    let last = if mode.is_public_append() {
        let started = std::time::Instant::now();
        match state.authoring.public_append_last_number(actor, id).await {
            Ok(value) => Some(value),
            Err(AuthorError::Missing) => return deny(StatusCode::NOT_FOUND),
            Err(_) => return preview_database_unavailable("append_last_number", started),
        }
    } else {
        None
    };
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
        Ok(published) => ChapterImportMode::for_book(published, input.publish_now),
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
            ChapterImportMode::ImmediateAppend => {
                publisher
                    .publish_imported_batch(actor, id, &key, &chapters)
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
            ChapterImportMode::ImmediateAppend => {
                state
                    .authoring
                    .publish_imported_chapter_batch(actor, id, &key, &chapters)
                    .await
            }
        }
    };
    match result {
        Ok(saved) => private_response(
            Json(ConfirmResponse {
                saved,
                book_url: format!("/books/{id}"),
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
