//! S019: authenticated metadata preview and explicit owner cover import.
use super::{deny, session_user, AuthState};
use crate::auth_cookies::private_response;
use axum::{
    extract::{Form, State},
    http::{header, HeaderMap, StatusCode},
    response::Response,
    Json,
};
use serde::Deserialize;
use tokio::sync::{Semaphore, SemaphorePermit};
use tor_accounts::{repositories::PgAccounts, services::security::session_token_digest};
use tor_ingest::services::book_metadata::{parse_rulate_card, RulateBookRef};

pub(crate) mod cover;
mod fetch;
mod taxonomy;

static ADMISSION: Semaphore = Semaphore::const_new(2);

fn enabled() -> bool {
    enabled_value(std::env::var("TOR_BOOK_METADATA_IMPORT_ENABLED"))
}

fn enabled_value(value: Result<String, std::env::VarError>) -> bool {
    match value {
        Ok(value) => value == "1",
        Err(std::env::VarError::NotPresent) => true,
        Err(std::env::VarError::NotUnicode(_)) => false,
    }
}

pub(super) fn panel(cover_enabled: bool) -> String {
    let metadata = if enabled() {
        include_str!("../../templates/book_metadata_import.html")
    } else {
        ""
    };
    let cover = if cover_enabled {
        include_str!("../../templates/new_book_cover.html")
    } else {
        ""
    };
    if metadata.is_empty() && cover.is_empty() {
        return String::new();
    }
    format!(
        r#"<div id="new-book-import-tools" class="author-editor__panel new-book-import-tools" hidden>{cover}{metadata}</div>"#
    )
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PreviewForm {
    url: String,
    csrf_token: String,
    #[serde(default)]
    include_cover: bool,
}

pub(super) async fn preview(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Form(form): Form<PreviewForm>,
) -> Response {
    if !enabled() {
        return deny(StatusCode::NOT_FOUND);
    }
    if headers.get(header::ORIGIN).and_then(|v| v.to_str().ok())
        != Some(state.cookies.origin.as_str())
        || !state.cookies.same_origin(&headers)
        || !state.cookies.valid_csrf(&headers, &form.csrf_token)
    {
        return deny(StatusCode::FORBIDDEN);
    }
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(status) => return deny(status),
    };
    match state.accounts.book_creation_allowed(actor).await {
        Ok(true) => {}
        Ok(false) => return deny(StatusCode::FORBIDDEN),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    }
    let Ok(book) = RulateBookRef::parse(&form.url) else {
        return deny(StatusCode::BAD_REQUEST);
    };
    let permit = match admit(&state.accounts, actor).await {
        Ok(permit) => permit,
        Err(status) => return deny(status),
    };
    match state
        .authoring
        .registration_source_exists(&book.canonical_url())
        .await
    {
        Ok(true) => return deny(StatusCode::CONFLICT),
        Ok(false) => {}
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    }
    let (client, page) = match fetch::load(book).await {
        Ok(result) => result,
        Err(status) => {
            tracing::warn!(book_url = %book.canonical_url(), status = %status, "Rulate metadata fetch failed");
            return deny(status);
        }
    };
    // Retain admission during blocking work even if the browser disconnects.
    let parsed = tokio::task::spawn_blocking(move || {
        let card = parse_rulate_card(book, &page);
        (card, permit)
    })
    .await;
    let (data, permit) = match parsed {
        Ok((Ok(data), permit)) => (data, permit),
        Ok((Err(error), _permit)) => {
            tracing::warn!(book_url = %book.canonical_url(), ?error, "Rulate metadata card parse failed");
            return deny(StatusCode::BAD_GATEWAY);
        }
        Err(error) => {
            tracing::warn!(book_url = %book.canonical_url(), ?error, "Rulate metadata parse task failed");
            return deny(StatusCode::BAD_GATEWAY);
        }
    };
    // The parser supplies the canonical, same-host raster URL, never a URL
    // sent by the browser. A failed cover does not discard the metadata.
    let cover_preview = if form.include_cover && state.cover_upload_enabled {
        match data.cover_url.as_deref() {
            Some(url) => fetch::preview_cover(&client, url, permit).await.ok(),
            None => None,
        }
    } else {
        None
    };
    private_response(
        Json(serde_json::json!({
            "translation_url": data.translation_url,
            "title": data.title,
            "alternate_title": data.alternate_title,
            "description": data.description,
            "genres": taxonomy::distinct_candidates(data.genre_candidates),
            "tags": taxonomy::distinct_candidates(data.tag_candidates),
            "fandoms": taxonomy::distinct_candidates(data.fandom_candidates),
            "html_taxonomy_available": data.html_taxonomy_available,
            "cover_available": data.cover_url.is_some(),
            "cover_preview": cover_preview
        })),
        &[],
    )
}

/// A cover import and a metadata preview share one outbound admission budget.
/// Database errors fail closed. No per-request proxy or credentials.
async fn admit(accounts: &PgAccounts, actor: i64) -> Result<SemaphorePermit<'static>, StatusCode> {
    let permit = ADMISSION
        .try_acquire()
        .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
    for (key, limit) in [
        (
            session_token_digest(&format!("book-metadata:actor:{actor}")),
            5,
        ),
        (session_token_digest("book-metadata:global"), 30),
    ] {
        match accounts.permit_auth_attempt(&key, limit, 60).await {
            Ok(true) => {}
            Ok(false) => return Err(StatusCode::TOO_MANY_REQUESTS),
            Err(_) => return Err(StatusCode::SERVICE_UNAVAILABLE),
        }
    }
    Ok(permit)
}

#[cfg(test)]
mod tests {
    use super::enabled_value;
    use std::{env::VarError, ffi::OsString};

    #[test]
    fn metadata_import_defaults_on_and_respects_explicit_stop() {
        assert!(enabled_value(Err(VarError::NotPresent)));
        assert!(enabled_value(Ok("1".into())));
        for value in ["0", "", "true", "false", "2", " 1"] {
            assert!(!enabled_value(Ok(value.into())), "{value:?}");
        }
        assert!(!enabled_value(Err(VarError::NotUnicode(OsString::from(
            "invalid"
        )))));
    }
}
