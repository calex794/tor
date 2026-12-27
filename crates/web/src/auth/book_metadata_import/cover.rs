//! Explicit owner action on an existing book. Only a saved Rulate source
//! is eligible. No external URL, image hotlink, new media slot or moderation bypass.
use super::{admit, enabled, fetch, AuthState};
use crate::pages::escape_html;
use axum::{body::Bytes, http::StatusCode, response::Html};
use tor_accounts::repositories::PgAccounts;
use tor_books::repositories::postgres::PgAuthoring;
use tor_ingest::services::book_metadata::RulateBookRef;

fn source_refs<'a>(links: impl IntoIterator<Item = &'a str>) -> Vec<RulateBookRef> {
    let mut result = Vec::new();
    for link in links {
        if let Ok(book) = RulateBookRef::parse(link) {
            if !result.contains(&book) {
                result.push(book);
            }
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

fn panel(id: i64, csrf: &str, sources: &[RulateBookRef]) -> String {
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
    include_str!("../../../templates/rulate_cover_import.html")
        .replace("<!--BOOK_ID-->", &id.to_string())
        .replace("<!--CSRF_TOKEN-->", &escape_html(csrf))
        .replace("<!--RULATE_SOURCES-->", &options)
}

pub(in crate::auth) async fn settings(
    html: Html<String>,
    state: &AuthState,
    (actor, id): (i64, i64),
    csrf: &str,
) -> Html<String> {
    let content = if enabled() {
        let sources = saved_sources(&state.authoring, actor, id)
            .await
            .unwrap_or_default();
        panel(id, csrf, &sources)
    } else {
        String::new()
    };
    Html(html.0.replace("<!--RULATE_COVER_IMPORT-->", &content))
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
) -> Result<(&'static str, Bytes), StatusCode> {
    if !enabled() {
        return Err(StatusCode::NOT_FOUND);
    }
    let book = RulateBookRef::parse(raw).map_err(|_| StatusCode::BAD_REQUEST)?;
    if !saved_sources(authoring, actor, id).await?.contains(&book) {
        return Err(StatusCode::BAD_REQUEST);
    }
    let permit = admit(accounts, actor).await?;
    let (mime, bytes) = fetch::load_cover(book, permit).await?;
    Ok((mime, Bytes::from(bytes)))
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let html = panel(42, "<unsafe>", &sources);
        assert!(html.contains(r#"action="/me/books/42/cover""#));
        assert!(html.contains(r#"value="&lt;unsafe&gt;""#));
        assert_eq!(html.matches("<option ").count(), 2);
        assert!(html.contains("https://tl.rulate.ru/book/123456"));
        assert!(!html.contains("localhost"));
        assert!(!html.contains("example.test"));
        assert!(panel(42, "csrf", &[]).is_empty());
    }
}
