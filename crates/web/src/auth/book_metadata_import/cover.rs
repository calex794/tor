//! Explicit owner action on an existing book: a direct HTTPS image or a
//! saved Rulate book source. Both use the existing moderated cover slot.
use super::{admit, enabled, fetch, AuthState};
use axum::{
    body::Bytes,
    http::StatusCode,
    response::{Redirect, Response},
};
use serde::Deserialize;
use tor_accounts::repositories::PgAccounts;
use tor_books::{
    repositories::{
        cover_slots::{PgCoverSlots, PublicCoverKind},
        postgres::{ManagedBookSourceLinks, PgAuthoring},
    },
    services::authoring::OwnedBook,
};
use tor_ingest::services::{book_metadata::RulateBookRef, image_pipeline::ImagePipelineError};

fn source_refs<'a>(links: impl IntoIterator<Item = &'a str>) -> Vec<RulateBookRef> {
    let mut result = Vec::new();
    for link in links {
        if let Ok(book) = RulateBookRef::parse(link)
            && !result.contains(&book)
        {
            result.push(book);
        }
    }
    result
}

async fn saved_sources(
    authoring: &PgAuthoring,
    actor: i64,
    id: i64,
) -> Result<Vec<RulateBookRef>, StatusCode> {
    let links = authoring
        .manageable_book_source_links(actor, id)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok(source_refs(
        std::iter::once(links.primary.as_str()).chain(links.extra.iter().map(String::as_str)),
    ))
}

#[derive(Deserialize, Default)]
pub(in crate::auth) struct ImportFeedback {
    rulate_error: Option<String>,
    cover_error: Option<String>,
    tab: Option<String>,
    pub(in crate::auth) participant: Option<String>,
}

impl ImportFeedback {
    pub(in crate::auth) fn selected_tab(&self) -> Option<&'static str> {
        match self.tab.as_deref() {
            Some("main") => Some("main"),
            Some("origin") => Some("origin"),
            Some("access") => Some("access"),
            Some("release") => Some("release"),
            Some("team") => Some("team"),
            _ => None,
        }
    }

    fn upload_message(&self) -> &'static str {
        match self.cover_error.as_deref() {
            Some("invalid-image") => {
                "Не удалось обработать обложку. Поддерживаются изображения JPG, PNG и WebP."
            }
            Some("mime-mismatch") => "Формат файла не совпадает с его содержимым.",
            Some("image-animation") => "Анимированные обложки не поддерживаются.",
            Some("image-dimensions") => {
                "Размер обложки превышает 5000 пикселей по стороне или 24 млн пикселей."
            }
            Some("image-container") => "Файл изображения повреждён или содержит лишние данные.",
            Some("image-metadata") => "Обложка содержит неподдерживаемые служебные данные.",
            Some("image-decode") => "Не удалось прочитать данные изображения.",
            Some("image-unavailable") => {
                "Обработка изображений временно недоступна. Повторите попытку."
            }
            Some("too-large") => "Обложка пуста или превышает допустимый размер 8 МиБ.",
            Some("invalid-link") => {
                "Укажите прямую HTTPS-ссылку на изображение или сохранённую страницу книги."
            }
            Some("missing-input") => "Выберите файл или вставьте ссылку на изображение.",
            _ => "",
        }
    }

    fn message(&self) -> Option<&'static str> {
        let message = match self.rulate_error.as_deref() {
            Some("unavailable") => {
                "Не удалось скачать изображение. Проверьте ссылку или выберите файл вручную."
            }
            Some("missing") => "По ссылке не найдена доступная обложка поддерживаемого формата.",
            Some("invalid-image") => {
                "Изображение по ссылке не прошло проверку. Выберите JPG, PNG или WebP вручную."
            }
            _ => return None,
        };
        Some(message)
    }
}

pub(crate) enum DownloadError {
    Rejected(StatusCode),
    Remote(StatusCode),
}

pub(crate) fn import_failure(id: i64, status: StatusCode) -> Response {
    let code = match status {
        StatusCode::NOT_FOUND => "missing",
        StatusCode::UNSUPPORTED_MEDIA_TYPE => "invalid-image",
        _ => "unavailable",
    };
    crate::auth_cookies::private_response(
        Redirect::to(&format!(
            "/me/books/{id}/settings?rulate_error={code}#bp-cover"
        )),
        &[],
    )
}

pub(crate) fn upload_failure(id: i64, status: StatusCode) -> Response {
    let code = match status {
        StatusCode::PAYLOAD_TOO_LARGE => "too-large",
        StatusCode::BAD_REQUEST => "invalid-link",
        StatusCode::UNPROCESSABLE_ENTITY => "missing-input",
        _ => "invalid-image",
    };
    upload_feedback(id, code)
}

fn upload_feedback(id: i64, code: &'static str) -> Response {
    crate::auth_cookies::private_response(
        Redirect::to(&format!(
            "/me/books/{id}/settings?cover_error={code}#bp-cover"
        )),
        &[],
    )
}

fn image_error_code(error: &ImagePipelineError) -> &'static str {
    use ImagePipelineError::*;
    match error {
        EmptySource | SourceTooLarge => "too-large",
        UnsupportedFormat => "invalid-image",
        ContentTypeMismatch => "mime-mismatch",
        InvalidContainer | TrailingData => "image-container",
        MetadataForbidden => "image-metadata",
        AnimationForbidden => "image-animation",
        DimensionsExceeded => "image-dimensions",
        Decode(_) => "image-decode",
        Transform(_) | Encode(_) => "image-unavailable",
    }
}

/// RIL's SQLx-only subscriber does not emit application warnings. Keep this
/// diagnostic independent of tracing and log only fixed codes, never raw
/// filenames, image bytes, URLs, credentials or decoder error text.
pub(crate) fn image_failure(
    id: i64,
    imported: bool,
    stage: &'static str,
    error: &ImagePipelineError,
) -> Response {
    let code = image_error_code(error);
    eprintln!("TOR_COVER_REJECTED book_id={id} imported={imported} stage={stage} reason={code}");
    if imported {
        import_failure(id, StatusCode::UNSUPPORTED_MEDIA_TYPE)
    } else {
        upload_feedback(id, code)
    }
}

pub(crate) fn image_worker_unavailable(id: i64, imported: bool) -> Response {
    if imported {
        import_failure(id, StatusCode::SERVICE_UNAVAILABLE)
    } else {
        upload_feedback(id, "image-unavailable")
    }
}

fn panel(sources: &[RulateBookRef], feedback: &ImportFeedback) -> String {
    let options = sources
        .iter()
        .map(|book| {
            let url = book.canonical_url();
            format!(r#"<option value="{url}"></option>"#)
        })
        .collect::<Vec<_>>()
        .join("");
    let message = feedback.message().map_or_else(String::new, |message| {
        format!(r#"<p class="rulate-cover-feedback" role="alert">{message}</p>"#)
    });
    include_str!("../../../templates/rulate_cover_import.html")
        .replace("<!--RULATE_ERROR-->", &message)
        .replace("<!--RULATE_SOURCES-->", &options)
}

/// The caller has already checked owner membership and the live upload flag.
pub(in crate::auth) async fn owner_panel(
    state: &AuthState,
    actor: i64,
    book: &OwnedBook,
    links: &ManagedBookSourceLinks,
    csrf: &str,
    feedback: &ImportFeedback,
) -> Result<String, StatusCode> {
    let slots = PgCoverSlots::new(state.accounts.pool().clone());
    let latest = slots
        .owner_latest_status(book.id, actor)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let current = slots
        .owner_view(actor, book.id, PublicCoverKind::Main)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        .is_some();
    let content = if enabled() {
        let sources = source_refs(
            std::iter::once(links.primary.as_str()).chain(links.extra.iter().map(String::as_str)),
        );
        panel(&sources, feedback)
    } else {
        String::new()
    };
    Ok(
        crate::author_chapter_pages::cover_form(book, csrf, latest.as_deref(), current)
            .replace("<!--COVER_ERROR-->", feedback.upload_message())
            .replace("<!--RULATE_COVER_IMPORT-->", &content),
    )
}

/// Called only after the native upload handler's owner/session/CSRF checks.
/// Recheck a saved book source immediately before fetching. This compatibility
/// path accepts only canonical Rulate book references.
pub(crate) async fn download(
    accounts: &PgAccounts,
    authoring: &PgAuthoring,
    actor: i64,
    id: i64,
    raw: &str,
) -> Result<(&'static str, Bytes), DownloadError> {
    if !enabled() {
        return Err(DownloadError::Rejected(StatusCode::NOT_FOUND));
    }
    let book =
        RulateBookRef::parse(raw).map_err(|_| DownloadError::Rejected(StatusCode::BAD_REQUEST))?;
    if !saved_sources(authoring, actor, id)
        .await
        .map_err(DownloadError::Rejected)?
        .contains(&book)
    {
        return Err(DownloadError::Rejected(StatusCode::BAD_REQUEST));
    }
    let permit = admit(accounts, actor)
        .await
        .map_err(DownloadError::Rejected)?;
    let (mime, bytes) = fetch::load_cover(book, permit)
        .await
        .map_err(DownloadError::Remote)?;
    Ok((mime, Bytes::from(bytes)))
}

/// New link field: preserve saved-book ownership checks for Rulate book pages;
/// every other link must be a direct, bounded HTTPS raster request.
pub(crate) async fn download_link(
    accounts: &PgAccounts,
    authoring: &PgAuthoring,
    actor: i64,
    id: i64,
    raw: &str,
) -> Result<(&'static str, Bytes), DownloadError> {
    if !enabled() {
        return Err(DownloadError::Rejected(StatusCode::NOT_FOUND));
    }
    if RulateBookRef::parse(raw).is_ok() {
        return download(accounts, authoring, actor, id, raw).await;
    }
    let url = fetch::direct_cover_url(raw).map_err(DownloadError::Rejected)?;
    let permit = admit(accounts, actor)
        .await
        .map_err(DownloadError::Rejected)?;
    let (mime, bytes) = fetch::load_direct_cover(url, permit)
        .await
        .map_err(DownloadError::Remote)?;
    Ok((mime, Bytes::from(bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_failure_returns_to_owner_editor_with_fixed_feedback_code() {
        for (status, code) in [
            (StatusCode::BAD_GATEWAY, "unavailable"),
            (StatusCode::NOT_FOUND, "missing"),
            (StatusCode::UNSUPPORTED_MEDIA_TYPE, "invalid-image"),
        ] {
            let response = import_failure(42, status);
            assert_eq!(response.status(), StatusCode::SEE_OTHER);
            assert_eq!(
                response.headers()[axum::http::header::LOCATION],
                format!("/me/books/42/settings?rulate_error={code}#bp-cover")
            );
            assert_eq!(
                response.headers()[axum::http::header::CACHE_CONTROL],
                "no-store"
            );
        }
    }

    #[test]
    fn link_field_suggests_only_saved_canonical_book_references() {
        let sources = source_refs([
            "https://example.test/book/12",
            "http://rulate.ru/book/123456/",
            "https://tl.rulate.ru/book/123456?from=1",
            "https://tl.rulate.ru/book/123457",
            "https://tl.rulate.ru@localhost/book/123458",
            "https://tl.rulate.ru/i/book/24/2/123.jpg",
        ]);
        assert_eq!(sources.len(), 2);
        let html = panel(&sources, &ImportFeedback::default());
        assert!(html.contains(r#"name="cover_url""#));
        assert!(!html.contains("<form"));
        assert_eq!(html.matches("<option ").count(), 2);
        assert!(html.contains("https://tl.rulate.ru/book/123456"));
        assert!(!html.contains("localhost"));
        assert!(!html.contains("example.test"));
        assert!(panel(&[], &ImportFeedback::default()).contains(r#"name="cover_url""#));
        assert!(!html.contains("role=\"alert\""));
        let failed = panel(
            &sources,
            &ImportFeedback {
                rulate_error: Some("unavailable".into()),
                ..ImportFeedback::default()
            },
        );
        assert!(failed.contains(r#"class="rulate-cover-feedback" role="alert""#));
        assert!(failed.contains("Не удалось скачать"));
        let unknown = panel(
            &sources,
            &ImportFeedback {
                rulate_error: Some("<script>bad</script>".into()),
                ..ImportFeedback::default()
            },
        );
        assert!(!unknown.contains("<script>"));
        assert!(!unknown.contains("role=\"alert\""));
    }
}
