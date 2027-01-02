//! E-05/S014: reader-private creator list and unfollow by canonical actor.
#![forbid(unsafe_code)]

use super::{deny, session_user, AuthState};
use crate::{auth_cookies::private_response, pages};
use axum::{
    extract::{Form, Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{Redirect, Response},
    routing::{get, post},
    Router,
};
use serde::Deserialize;
use std::fmt::Write as _;
use tor_social::services::follow::CreatorFollowError;

#[derive(Default, Deserialize)]
pub(super) struct Cursor {
    after: Option<i64>,
}

#[derive(Deserialize)]
pub(super) struct CsrfForm {
    csrf_token: Option<String>,
    confirmed_period_id: Option<i64>,
    restore_period_id: Option<i64>,
    return_to_creators: Option<String>,
}

pub(super) fn router() -> Router<AuthState> {
    Router::new()
        .route("/me/creators", get(page))
        .route("/me/creators/{id}/unfollow", post(unfollow))
        .route("/users/{target_user_id}/subscribe", post(subscribe_profile))
        .route(
            "/users/{target_user_id}/unsubscribe",
            post(unsubscribe_profile),
        )
}

fn profile_path(name: &str) -> String {
    let mut path = String::from("/users/");
    for byte in name.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            path.push(char::from(byte));
        } else {
            write!(path, "%{byte:02X}").expect("String");
        }
    }
    path
}

async fn write(
    state: &AuthState,
    target_id: u64,
    headers: &HeaderMap,
    form: &CsrfForm,
    subscribe: bool,
) -> Response {
    if !state.cookies.same_origin(headers)
        || !state
            .cookies
            .valid_csrf(headers, form.csrf_token.as_deref().unwrap_or(""))
    {
        return deny(StatusCode::FORBIDDEN);
    }
    let actor = match session_user(state, headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(status) => return deny(status),
    };
    let creator = match i64::try_from(target_id) {
        Ok(creator) if creator > 0 => creator,
        _ => return deny(StatusCode::BAD_REQUEST),
    };
    let destination = if form.return_to_creators.as_deref() == Some("1") {
        "/me/creators".to_owned()
    } else {
        match state.accounts.public_profile_address_parts(creator).await {
            Ok(Some((_, Some(handle)))) => format!("/users/by-handle/{handle}"),
            Ok(Some((Some(name), None))) => profile_path(&name),
            Ok(_) => "/me/creators".to_owned(),
            Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
        }
    };
    if !subscribe {
        return confirm_or_unfollow(state, actor, creator, form, &format!("/users/{creator}/unsubscribe"), &destination)
            .await;
    }
    match state
        .creator_follows
        .follow_profile_with_restore(actor, creator, form.restore_period_id)
        .await
    {
        Ok(_) => private_response(Redirect::to(&destination), &[]),
        Err(error) => deny(error_status(error)),
    }
}

pub(super) async fn subscribe_profile(
    State(state): State<AuthState>,
    Path(target_id): Path<u64>,
    headers: HeaderMap,
    Form(form): Form<CsrfForm>,
) -> Response {
    write(&state, target_id, &headers, &form, true).await
}

pub(super) async fn unsubscribe_profile(
    State(state): State<AuthState>,
    Path(target_id): Path<u64>,
    headers: HeaderMap,
    Form(form): Form<CsrfForm>,
) -> Response {
    write(&state, target_id, &headers, &form, false).await
}

fn error_status(error: CreatorFollowError) -> StatusCode {
    match error {
        CreatorFollowError::Invalid => StatusCode::BAD_REQUEST,
        CreatorFollowError::NotFound => StatusCode::NOT_FOUND,
        CreatorFollowError::Forbidden => StatusCode::FORBIDDEN,
        CreatorFollowError::Conflict => StatusCode::CONFLICT,
        CreatorFollowError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
    }
}

pub(super) async fn page(
    State(state): State<AuthState>,
    Query(query): Query<Cursor>,
    headers: HeaderMap,
) -> Response {
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return private_response(Redirect::to("/login"), &[]),
        Err(status) => return deny(status),
    };
    let mut rows = match state.creator_follows.list_manageable(actor, query.after).await {
        Ok(rows) => rows,
        Err(error) => return deny(error_status(error)),
    };
    let next = if rows.len() > 20 {
        rows.truncate(20);
        rows.last().map(|row| row.creator.period_id)
    } else {
        None
    };
    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
    private_response(pages::creator_follows(&rows, next, &csrf), &cookies)
}

pub(super) async fn unfollow(
    State(state): State<AuthState>,
    Path(id): Path<u64>,
    headers: HeaderMap,
    Form(form): Form<CsrfForm>,
) -> Response {
    if !state.cookies.same_origin(&headers)
        || !state
            .cookies
            .valid_csrf(&headers, form.csrf_token.as_deref().unwrap_or(""))
    {
        return deny(StatusCode::FORBIDDEN);
    }
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(status) => return deny(status),
    };
    let creator = match i64::try_from(id) {
        Ok(id) if id > 0 => id,
        _ => return deny(StatusCode::BAD_REQUEST),
    };
    confirm_or_unfollow(
        &state,
        actor,
        creator,
        &form,
        &format!("/me/creators/{creator}/unfollow"),
        "/me/creators",
    )
    .await
}

async fn confirm_or_unfollow(
    state: &AuthState,
    actor: i64,
    creator: i64,
    form: &CsrfForm,
    action: &str,
    destination: &str,
) -> Response {
    if let Some(period) = form.confirmed_period_id {
        return match state.creator_follows.unfollow_confirmed(actor, creator, period).await {
            Ok(()) => private_response(Redirect::to(destination), &[]),
            Err(error) => deny(error_status(error)),
        };
    }
    match state.creator_follows.loyalty_state(actor, creator).await {
        Ok(Some(loyalty)) if loyalty.active => private_response(
            pages::creator_unfollow_confirmation(
                action,
                destination,
                form.csrf_token.as_deref().unwrap_or(""),
                loyalty,
            ),
            &[],
        ),
        Ok(_) => private_response(Redirect::to(destination), &[]),
        Err(error) => deny(error_status(error)),
    }
}
