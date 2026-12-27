//! S019: authenticated metadata preview only. Never creates a Book.
use super::{deny, session_user, AuthState};
use crate::auth_cookies::private_response;
use axum::{
    extract::{Form, State},
    http::{header, HeaderMap, StatusCode},
    response::Response,
    Json,
};
use serde::Deserialize;
use tokio::sync::Semaphore;
use tor_accounts::services::security::session_token_digest;
use tor_ingest::services::book_metadata::{parse_rulate_card, RulateBookRef};

mod fetch;
mod taxonomy;

static ADMISSION: Semaphore = Semaphore::const_new(2);

fn enabled() -> bool {
    std::env::var("TOR_BOOK_METADATA_IMPORT_ENABLED").as_deref() == Ok("1")
}

pub(super) fn panel() -> &'static str {
    if enabled() {
        include_str!("../../templates/book_metadata_import.html")
    } else {
        ""
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PreviewForm {
    url: String,
    csrf_token: String,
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
    let Ok(book) = RulateBookRef::parse(&form.url) else {
        return deny(StatusCode::BAD_REQUEST);
    };
    let Ok(permit) = ADMISSION.try_acquire() else {
        return deny(StatusCode::TOO_MANY_REQUESTS);
    };
    // Independent per-account and global limits; reuse existing atomic PG
    // attempt counters. A database failure must not allow egress.
    for (key, limit) in [
        (
            session_token_digest(&format!("book-metadata:actor:{actor}")),
            5,
        ),
        (session_token_digest("book-metadata:global"), 30),
    ] {
        match state.accounts.permit_auth_attempt(&key, limit, 60).await {
            Ok(true) => {}
            Ok(false) => return deny(StatusCode::TOO_MANY_REQUESTS),
            Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
        }
    }
    let page = match fetch::load(book).await {
        Ok(page) => page,
        Err(status) => return deny(status),
    };
    // Retain admission during blocking work even if the browser disconnects.
    let parsed = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        parse_rulate_card(book, &page)
    })
    .await;
    let Ok(Ok(data)) = parsed else {
        return deny(StatusCode::BAD_GATEWAY);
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
            "html_taxonomy_available": data.html_taxonomy_available
        })),
        &[],
    )
}
