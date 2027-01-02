//! Revision-checked cross-device position API. No paid text is serialized.
#![forbid(unsafe_code)]

use super::{deny, session_security::activity_cookies, session_user, AuthState};
use crate::auth_cookies::private_response;
use axum::{
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    response::Response,
    Json,
};
use serde::{Deserialize, Serialize};
use tor_reading::domain::renderer::valid_reader_length;
use tor_reading::services::{
    progress::{is_completed_place, reader_blocks, valid_text_place, ReadingPlace},
    sync::{positive_id, StoredProgress, SyncError, SyncReceipt},
};

#[derive(Deserialize)]
pub(super) struct FreeLookup {
    chapter_id: String,
}

#[derive(Deserialize)]
pub(super) struct ArchivedFreeLookup {
    chapter_id: String,
    version_id: String,
}

#[derive(Deserialize)]
pub(super) struct PurchasedLookup {
    purchase_id: String,
    chapter_id: String,
    version_id: String,
}

#[derive(Deserialize)]
pub(super) struct FreeSave {
    chapter_id: String,
    version_id: String,
    block_id: i32,
    char_offset: i32,
    expected_revision: i64,
}

#[derive(Deserialize)]
pub(super) struct PurchasedSave {
    purchase_id: String,
    chapter_id: String,
    version_id: String,
    block_id: i32,
    char_offset: i32,
    expected_revision: i64,
}

#[derive(Serialize)]
struct PositionResponse {
    chapter_id: String,
    version_id: String,
    block_id: Option<i32>,
    char_offset: Option<i32>,
    revision: i64,
    updated_at: Option<String>,
}

pub(super) fn status(error: SyncError) -> StatusCode {
    match error {
        SyncError::Invalid => StatusCode::UNPROCESSABLE_ENTITY,
        SyncError::NotFound => StatusCode::NOT_FOUND,
        SyncError::Conflict => StatusCode::CONFLICT,
        SyncError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
    }
}

pub(super) fn id(raw: &str) -> Result<i64, StatusCode> {
    positive_id(raw).map_err(status)
}

pub(super) fn csrf(state: &AuthState, headers: &HeaderMap) -> bool {
    state.cookies.same_origin(headers)
        && headers
            .get("x-csrf-token")
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| state.cookies.valid_csrf(headers, value))
}

fn response(
    chapter_id: i64,
    version_id: i64,
    place: Option<ReadingPlace>,
    receipt: Option<SyncReceipt>,
) -> PositionResponse {
    PositionResponse {
        chapter_id: chapter_id.to_string(),
        version_id: version_id.to_string(),
        block_id: place.map(|p| p.block_index),
        char_offset: place.map(|p| p.char_offset),
        revision: receipt.as_ref().map_or(0, |r| r.revision),
        updated_at: receipt.map(|r| r.updated_at),
    }
}

fn actual_state(
    chapter_id: i64,
    version_id: i64,
    state: Option<StoredProgress>,
) -> PositionResponse {
    match state {
        Some(saved) => response(
            chapter_id,
            version_id,
            (saved.chapter_id == chapter_id && saved.version_id == version_id)
                .then_some(saved.place),
            Some(saved.receipt),
        ),
        None => response(chapter_id, version_id, None, None),
    }
}

pub(super) async fn get_free(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Query(query): Query<FreeLookup>,
) -> Response {
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(error) => {
            if error == StatusCode::SERVICE_UNAVAILABLE {
                progress_probe("active_session");
            }
            return deny(error);
        }
    };
    let chapter_id = match id(&query.chapter_id) {
        Ok(id) => id,
        Err(error) => return deny(error),
    };
    // The authenticated sync route must use the exact active session, just
    // like /read/{id}. An anonymous/basic-only chapter lookup falsely denies
    // adults with verified live age permission.
    let Some(token) = state.cookies.session_token(&headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    let digest = tor_accounts::services::security::session_token_digest(&token);
    let Ok(reader_chapter_id) = u64::try_from(chapter_id) else {
        return deny(StatusCode::UNPROCESSABLE_ENTITY);
    };
    let chapter = match state
        .reader
        .direct_chapter_for_session(reader_chapter_id, Some(&digest))
        .await
    {
        Ok(Some(chapter)) => chapter,
        Ok(None) => return deny(StatusCode::NOT_FOUND),
        Err(_) => {
            progress_probe("chapter_access");
            return deny(StatusCode::SERVICE_UNAVAILABLE);
        }
    };
    if !valid_reader_length(&chapter.body_markdown) {
        return deny(StatusCode::PAYLOAD_TOO_LARGE);
    }
    let Ok(version_id) = i64::try_from(chapter.version_id) else {
        return deny(StatusCode::NOT_FOUND);
    };
    match state
        .sync
        .free_state_for_session(actor, chapter_id, Some(&digest))
        .await
    {
        Ok(saved) => private_response(Json(actual_state(chapter_id, version_id, saved)), &[]),
        Err(error) => {
            let code = status(error);
            if code == StatusCode::SERVICE_UNAVAILABLE {
                progress_probe("position_read");
            }
            deny(code)
        }
    }
}

fn progress_probe(phase: &'static str) {
    // Fixed labels on a disposable CI runner only; no account or chapter identifiers.
    static DIAGNOSTIC: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if *DIAGNOSTIC.get_or_init(|| {
        std::env::var("GITHUB_ACTIONS").as_deref() == Ok("true")
            && std::env::var("TOR_FLOW_SCALE_DIAGNOSTIC_LOG").as_deref() == Ok("1")
    }) {
        eprintln!("free progress unavailable phase={phase}");
    }
}

pub(super) async fn put_free(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Json(command): Json<FreeSave>,
) -> Response {
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(error) => return deny(error),
    };
    if !csrf(&state, &headers) {
        return deny(StatusCode::FORBIDDEN);
    }
    let (chapter_id, version_id) = match (id(&command.chapter_id), id(&command.version_id)) {
        (Ok(chapter_id), Ok(version_id)) => (chapter_id, version_id),
        (Err(error), _) | (_, Err(error)) => return deny(error),
    };
    // The authenticated sync route must use the exact active session, just
    // like /read/{id}. An anonymous/basic-only chapter lookup falsely denies
    // adults with verified live age permission.
    let Some(token) = state.cookies.session_token(&headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    let digest = tor_accounts::services::security::session_token_digest(&token);
    let Ok(reader_chapter_id) = u64::try_from(chapter_id) else {
        return deny(StatusCode::UNPROCESSABLE_ENTITY);
    };
    let chapter = match state
        .reader
        .direct_chapter_for_session(reader_chapter_id, Some(&digest))
        .await
    {
        Ok(Some(chapter)) => chapter,
        Ok(None) => return deny(StatusCode::NOT_FOUND),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    if !valid_reader_length(&chapter.body_markdown) {
        return deny(StatusCode::PAYLOAD_TOO_LARGE);
    }
    if i64::try_from(chapter.version_id).ok() != Some(version_id) {
        return deny(StatusCode::CONFLICT);
    }
    let place = ReadingPlace {
        block_index: command.block_id,
        char_offset: command.char_offset,
    };
    match state
        .sync
        .free_source_position(chapter_id, version_id, place)
        .await
    {
        Ok((true, _)) => (),
        Ok(_) => return deny(StatusCode::UNPROCESSABLE_ENTITY),
        Err(error) => return deny(status(error)),
    }
    match state
        .sync
        .save_free_for_session(
            actor,
            chapter_id,
            version_id,
            place,
            command.expected_revision,
            Some(&digest),
        )
        .await
    {
        Ok(receipt) => private_response(
            Json(response(chapter_id, version_id, Some(place), Some(receipt))),
            &activity_cookies(&state, &headers).await,
        ),
        Err(error) => deny(status(error)),
    }
}

/// Read a CAS receipt from the exact immutable saved-free edition only.
/// A previous public V2 position may supply revision, never an archive grant.
pub(super) async fn get_archived_free(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Query(query): Query<ArchivedFreeLookup>,
) -> Response {
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(error) => return deny(error),
    };
    let (chapter_id, version_id) = match (id(&query.chapter_id), id(&query.version_id)) {
        (Ok(chapter_id), Ok(version_id)) => (chapter_id, version_id),
        (Err(error), _) | (_, Err(error)) => return deny(error),
    };
    let Some(token) = state.cookies.session_token(&headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    let digest = tor_accounts::services::security::session_token_digest(&token);
    match state
        .sync
        .archived_free_state(actor, chapter_id, version_id, &digest)
        .await
    {
        Ok(saved) => private_response(Json(actual_state(chapter_id, version_id, saved)), &[]),
        Err(error) => deny(status(error)),
    }
}

/// Save only deliberate scroll progress. No new completion/ranking evidence.
pub(super) async fn put_archived_free(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Json(command): Json<FreeSave>,
) -> Response {
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(error) => return deny(error),
    };
    if !csrf(&state, &headers) {
        return deny(StatusCode::FORBIDDEN);
    }
    let (chapter_id, version_id) = match (id(&command.chapter_id), id(&command.version_id)) {
        (Ok(chapter_id), Ok(version_id)) => (chapter_id, version_id),
        (Err(error), _) | (_, Err(error)) => return deny(error),
    };
    let Some(token) = state.cookies.session_token(&headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    let digest = tor_accounts::services::security::session_token_digest(&token);
    let place = ReadingPlace {
        block_index: command.block_id,
        char_offset: command.char_offset,
    };
    match state
        .sync
        .save_archived_free(
            actor,
            chapter_id,
            version_id,
            place,
            command.expected_revision,
            &digest,
        )
        .await
    {
        Ok(receipt) => private_response(
            Json(response(chapter_id, version_id, Some(place), Some(receipt))),
            &activity_cookies(&state, &headers).await,
        ),
        Err(error) => deny(status(error)),
    }
}

pub(super) async fn get_purchased(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Query(query): Query<PurchasedLookup>,
) -> Response {
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(error) => return deny(error),
    };
    let (purchase_id, chapter_id, version_id) = match (
        id(&query.purchase_id),
        id(&query.chapter_id),
        id(&query.version_id),
    ) {
        (Ok(purchase_id), Ok(chapter_id), Ok(version_id)) => (purchase_id, chapter_id, version_id),
        (Err(error), _, _) | (_, Err(error), _) | (_, _, Err(error)) => return deny(error),
    };
    match state
        .sync
        .purchased_state(actor, purchase_id, chapter_id, version_id)
        .await
    {
        Ok(saved) => private_response(Json(actual_state(chapter_id, version_id, saved)), &[]),
        Err(error) => deny(status(error)),
    }
}

pub(super) async fn put_purchased(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Json(command): Json<PurchasedSave>,
) -> Response {
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(error) => return deny(error),
    };
    if !csrf(&state, &headers) {
        return deny(StatusCode::FORBIDDEN);
    }
    let (purchase_id, chapter_id, version_id) = match (
        id(&command.purchase_id),
        id(&command.chapter_id),
        id(&command.version_id),
    ) {
        (Ok(purchase_id), Ok(chapter_id), Ok(version_id)) => (purchase_id, chapter_id, version_id),
        (Err(error), _, _) | (_, Err(error), _) | (_, _, Err(error)) => return deny(error),
    };
    let body = match state
        .sync
        .purchased_body_for_validation(actor, purchase_id, chapter_id, version_id)
        .await
    {
        Ok(Some(body)) => body,
        Ok(None) => return deny(StatusCode::NOT_FOUND),
        Err(error) => return deny(status(error)),
    };
    let place = ReadingPlace {
        block_index: command.block_id,
        char_offset: command.char_offset,
    };
    let blocks = reader_blocks(&body);
    if valid_text_place(place, &blocks).is_err() {
        return deny(StatusCode::UNPROCESSABLE_ENTITY);
    }
    let completed = is_completed_place(place, &blocks);
    match state
        .sync
        .save_purchased(
            actor,
            purchase_id,
            chapter_id,
            version_id,
            place,
            command.expected_revision,
        )
        .await
    {
        Ok(receipt) => {
            if completed {
                // This exact C fact is durable before F sees it. A busy
                // comparison stays in the outbox for the background worker.
                if let Ok(Some(event_id)) = state.sync.completion_event_id(actor, chapter_id).await
                    && state
                        .rankings
                        .accept_completed_chapter(&event_id)
                        .await
                        .is_err()
                {
                    tracing::warn!("paid chapter ranking delivery remains queued");
                }
            }
            private_response(
                Json(response(chapter_id, version_id, Some(place), Some(receipt))),
                &activity_cookies(&state, &headers).await,
            )
        }
        Err(error) => deny(status(error)),
    }
}
