//! Explicit owner action on an existing book. Only a saved Rulate source
//! is eligible. No external URL, image hotlink, new media slot or moderation bypass.
use super::{admit, enabled, fetch, AuthState};
use crate::pages::escape_html;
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
use tor_ingest::services::book_metadata::RulateBookRef;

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
}

impl ImportFeedback {
    fn upload_message(&self) -> &'static str {
        match self.cover_error.as_deref() {
            Some("invalid-image") => "Не удалось обработать обложку. Выберите обычный JPG, PNG или WebP до 8 МиБ, без анимации, размером до 5000 пикселей по каждой стороне.",
            Some("too-large") => "Обложка пуста или превышает допустимый размер 8 МиБ.",
            _ => "",
        }
    }

    fn message(&self) -> Option<&'static str> {
        let message = match self.rulate_error.as_deref() {
            Some("unavailable") => "Не удалось скачать страницу или изображение с Rulate. Попробуйте позже или выберите файл вручную.",
            Some("missing") => "На сохранённой странице Rulate не найдена доступная обложка поддерживаемого формата.",
            Some("invalid-image") => "Rulate вернул изображение, которое не прошло проверку. Выберите JPG, PNG или WebP вручную.",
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
    let code = if status == StatusCode::PAYLOAD_TOO_LARGE {
        "too-large"
    } else {
        "invalid-image"
    };
    crate::auth_cookies::private_response(
        Redirect::to(&format!(
            "/me/books/{id}/settings?cover_error={code}#bp-cover"
        )),
        &[],
    )
}

fn panel(id: i64, csrf: &str, sources: &[RulateBookRef], feedback: &ImportFeedback) -> String {
    if sources.is_empty() {
        return String::new();
    }
    let options = sources
        .iter()
        .map(|book| {
            let url = book.canonical_url();
            format!(r#"<option value="{url}">{url}</option>"#)
        })
        .collect::<Vec<_>>()
        .join("");
    let message = feedback.message().map_or_else(String::new, |message| {
        format!(r#"<p class="rulate-cover-feedback" role="alert">{message}</p>"#)
    });
    include_str!("../../../templates/rulate_cover_import.html")
        .replace("<!--RULATE_ERROR-->", &message)
        .replace("<!--BOOK_ID-->", &id.to_string())
        .replace("<!--CSRF_TOKEN-->", &escape_html(csrf))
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
        .public_variant(book.id, PublicCoverKind::Main)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        .is_some();
    let content = if enabled() {
        let sources = source_refs(
            std::iter::once(links.primary.as_str()).chain(links.extra.iter().map(String::as_str)),
        );
        panel(book.id, csrf, &sources, feedback)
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
/// Recheck the saved source immediately before fetching; arbitrary cover URLs
/// never enter the transport, and the same image validator runs on the result.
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
    fn panel_uses_only_saved_canonical_book_references_and_escaped_csrf() {
        let sources = source_refs([
            "https://example.test/book/12",
            "http://rulate.ru/book/123456/",
            "https://tl.rulate.ru/book/123456?from=1",
            "https://tl.rulate.ru/book/123457",
            "https://tl.rulate.ru@localhost/book/123458",
            "https://tl.rulate.ru/i/book/24/2/123.jpg",
        ]);
        assert_eq!(sources.len(), 2);
        let html = panel(42, "<unsafe>", &sources, &ImportFeedback::default());
        assert!(html.contains(r#"action="/me/books/42/cover""#));
        assert!(html.contains(r#"value="&lt;unsafe&gt;""#));
        assert_eq!(html.matches("<option ").count(), 2);
        assert!(html.contains("https://tl.rulate.ru/book/123456"));
        assert!(!html.contains("localhost"));
        assert!(!html.contains("example.test"));
        assert!(panel(42, "csrf", &[], &ImportFeedback::default()).is_empty());
        assert!(!html.contains("role=\"alert\""));
        let failed = panel(
            42,
            "csrf",
            &sources,
            &ImportFeedback {
                rulate_error: Some("unavailable".into()),
                ..ImportFeedback::default()
            },
        );
        assert!(failed.contains(r#"class="rulate-cover-feedback" role="alert""#));
        assert!(failed.contains("Не удалось скачать"));
        let unknown = panel(
            42,
            "csrf",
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
