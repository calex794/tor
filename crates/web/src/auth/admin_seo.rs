//! S060. Administrators may pin a verified sitemap, never change the public
//! SEO policy, select an arbitrary renderer or obtain chapter contents here.
use super::AuthState;
use crate::{
    auth_cookies::{deny, private_response},
    seo_http::preparation_generation,
};
use axum::{
    extract::{Path, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::Response,
    routing::{get, post},
    Json, Router,
};
use std::time::Duration;
use tor_accounts::services::security::session_token_digest;
use tor_search::{
    repositories::seo_rollout::{SeoRollout, SeoSwitch, SeoSwitchError},
    PgSearch,
};

pub(super) fn router() -> Router<AuthState> {
    Router::new()
        .route("/api/v1/odmen/seo-generations", get(status))
        .route(
            "/api/v1/odmen/seo-generations/{id}/activate",
            post(activate),
        )
        .route(
            "/api/v1/odmen/seo-generations/{id}/rollback",
            post(rollback),
        )
}

async fn administrator(state: &AuthState, headers: &HeaderMap) -> Result<[u8; 32], StatusCode> {
    let Some(token) = state.cookies.session_token(headers) else {
        return Err(StatusCode::UNAUTHORIZED);
    };
    let digest = session_token_digest(&token);
    let actor = match state.accounts.session_actor(&digest).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return Err(StatusCode::UNAUTHORIZED),
        Err(_) => return Err(StatusCode::SERVICE_UNAVAILABLE),
    };
    if !actor.administrator {
        return Err(StatusCode::FORBIDDEN);
    }
    Ok(digest)
}

fn response(snapshot: SeoRollout) -> Response {
    let mut result = private_response(Json(snapshot), &[]);
    if let Ok(tag) = HeaderValue::from_str(&format!("\"{}\"", snapshot.revision)) {
        result.headers_mut().insert(header::ETAG, tag);
    }
    result.headers_mut().insert(
        "x-robots-tag",
        HeaderValue::from_static("noindex, nofollow"),
    );
    result
}

async fn status(State(state): State<AuthState>, headers: HeaderMap) -> Response {
    if let Err(code) = administrator(&state, &headers).await {
        return deny(code);
    }
    let Some(configured) = preparation_generation() else {
        return deny(StatusCode::NOT_FOUND);
    };
    let search = PgSearch::new(state.accounts.pool().clone());
    match tokio::time::timeout(Duration::from_secs(4), search.seo_rollout(configured)).await {
        Ok(Ok(snapshot)) => response(snapshot),
        _ => deny(StatusCode::SERVICE_UNAVAILABLE),
    }
}

async fn activate(
    State(state): State<AuthState>,
    Path(id): Path<i64>,
    headers: HeaderMap,
) -> Response {
    write(state, id, headers, SeoSwitch::Activate).await
}

async fn rollback(
    State(state): State<AuthState>,
    Path(id): Path<i64>,
    headers: HeaderMap,
) -> Response {
    write(state, id, headers, SeoSwitch::Rollback).await
}

async fn write(state: AuthState, id: i64, headers: HeaderMap, operation: SeoSwitch) -> Response {
    let digest = match administrator(&state, &headers).await {
        Ok(digest) => digest,
        Err(code) => return deny(code),
    };
    let csrf = headers
        .get("x-csrf-token")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    if !state.cookies.same_origin(&headers) || !state.cookies.valid_csrf(&headers, csrf) {
        return deny(StatusCode::FORBIDDEN);
    }
    let Some(configured) = preparation_generation() else {
        return deny(StatusCode::NOT_FOUND);
    };
    let Some(expected) = headers
        .get(header::IF_MATCH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix('"')?.strip_suffix('"'))
        .and_then(|v| v.parse::<i64>().ok())
        .filter(|revision| *revision >= 0)
    else {
        return deny(StatusCode::PRECONDITION_REQUIRED);
    };
    let search = PgSearch::new(state.accounts.pool().clone());
    let switch = search.switch_seo_generation(&digest, configured, id, expected, operation);
    match tokio::time::timeout(Duration::from_secs(8), switch).await {
        Ok(Ok(snapshot)) => response(snapshot),
        Ok(Err(SeoSwitchError::Forbidden)) => deny(StatusCode::FORBIDDEN),
        Ok(Err(SeoSwitchError::Conflict)) => deny(StatusCode::CONFLICT),
        Ok(Err(SeoSwitchError::Empty)) => {
            private_response((StatusCode::CONFLICT, "EMPTY_GENERATION"), &[])
        }
        Ok(Err(SeoSwitchError::Incomplete)) => {
            private_response((StatusCode::CONFLICT, "INCOMPLETE_GENERATION"), &[])
        }
        _ => deny(StatusCode::SERVICE_UNAVAILABLE),
    }
}
