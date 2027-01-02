//! Private, same-origin cover bytes. No public object keys, grants or CDN URLs.
use super::{deny, session_user, AuthState};
use crate::auth_cookies::private_response;
use axum::{
    extract::{Path, State},
    http::{header, HeaderMap, StatusCode},
    response::Response,
    routing::get,
    Router,
};
use sha2::{Digest, Sha256};
use tor_accounts::services::security::session_token_digest;
use tor_books::repositories::cover_slots::{
    ModerationCurrentCover, PgCoverSlots, PrivateBookCover, PublicCoverKind,
};

pub(super) fn routes() -> Router<AuthState> {
    Router::new()
        .route("/me/books/{id}/cover/{variant}", get(owner_preview))
        .route(
            "/moderation/books/{id}/cover/card.webp",
            get(registration_preview),
        )
        .route(
            "/odmen/moderation/cover-preview/{kind}/{id}/{revision}/{slot}",
            get(admin_current_preview),
        )
}

async fn read(state: &AuthState, candidate: &PrivateBookCover) -> Result<Vec<u8>, StatusCode> {
    let Some(storage) = state.cover_preview_storage.as_ref() else {
        return Err(StatusCode::NOT_FOUND);
    };
    let bytes = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        storage.get_bounded(&candidate.storage_key, 8 * 1024 * 1024),
    )
    .await
    .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
    .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    let hash: [u8; 32] = Sha256::digest(&bytes).into();
    if hash != candidate.sha256 || i64::try_from(bytes.len()).ok() != Some(candidate.size_bytes) {
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    }
    Ok(bytes)
}

fn image(bytes: Vec<u8>) -> Response {
    private_response(
        (
            [
                (header::CONTENT_TYPE, "image/webp"),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
                (
                    header::HeaderName::from_static("cross-origin-resource-policy"),
                    "same-origin",
                ),
            ],
            bytes,
        ),
        &[],
    )
}

async fn owner_preview(
    State(state): State<AuthState>,
    Path((id, variant)): Path<(i64, String)>,
    headers: HeaderMap,
) -> Response {
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(status) => return deny(status),
    };
    let Some(kind) = variant
        .strip_suffix(".webp")
        .and_then(PublicCoverKind::from_route)
    else {
        return deny(StatusCode::NOT_FOUND);
    };
    let slots = PgCoverSlots::new(state.accounts.pool().clone());
    let candidate = match slots.owner_view(actor, id, kind).await {
        Ok(Some(candidate)) => candidate,
        Ok(None) => return deny(StatusCode::NOT_FOUND),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let bytes = match read(&state, &candidate).await {
        Ok(bytes) => bytes,
        Err(status) => return deny(status),
    };
    // Revalidate both session and candidate after the storage read.
    if session_user(&state, &headers).await.ok().flatten() != Some(actor)
        || slots
            .owner_view(actor, id, kind)
            .await
            .ok()
            .flatten()
            .as_ref()
            != Some(&candidate)
    {
        return deny(StatusCode::NOT_FOUND);
    }
    image(bytes)
}

async fn registration_preview(
    State(state): State<AuthState>,
    Path(id): Path<i64>,
    headers: HeaderMap,
) -> Response {
    let Some(token) = state.cookies.session_token(&headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    let digest = session_token_digest(&token);
    match state.accounts.session_actor(&digest).await {
        Ok(Some(actor)) if actor.moderator || actor.administrator => {}
        Ok(Some(_)) => return deny(StatusCode::FORBIDDEN),
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    }
    let slots = PgCoverSlots::new(state.accounts.pool().clone());
    let candidate = match slots.registration_preview(&digest, id).await {
        Ok(Some(candidate)) => candidate,
        Ok(None) => return deny(StatusCode::NOT_FOUND),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let bytes = match read(&state, &candidate).await {
        Ok(bytes) => bytes,
        Err(status) => return deny(status),
    };
    if slots
        .registration_preview(&digest, id)
        .await
        .ok()
        .flatten()
        .as_ref()
        != Some(&candidate)
    {
        return deny(StatusCode::NOT_FOUND);
    }
    image(bytes)
}

async fn admin_current_preview(
    State(state): State<AuthState>,
    Path((kind, id, revision, slot)): Path<(String, i64, i64, i64)>,
    headers: HeaderMap,
) -> Response {
    let Some(token) = state.cookies.session_token(&headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    let digest = session_token_digest(&token);
    match state.accounts.session_actor(&digest).await {
        Ok(Some(actor)) if actor.administrator => {}
        Ok(Some(_)) => return deny(StatusCode::FORBIDDEN),
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    }
    let scope = match kind.as_str() {
        "replacement" if revision == slot => ModerationCurrentCover::Replacement {
            request: id,
            slot_revision: slot,
        },
        "deletion" => ModerationCurrentCover::Deletion {
            book: id,
            request_revision: revision,
            slot_revision: slot,
        },
        "control" => ModerationCurrentCover::Control {
            book: id,
            visibility_revision: revision,
            slot_revision: slot,
        },
        _ => return deny(StatusCode::NOT_FOUND),
    };
    let slots = PgCoverSlots::new(state.accounts.pool().clone());
    let cover = match slots.moderation_current_preview(&digest, scope).await {
        Ok(Some(cover)) => cover,
        Ok(None) => return deny(StatusCode::NOT_FOUND),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let bytes = match read(&state, &cover).await {
        Ok(bytes) => bytes,
        Err(status) => return deny(status),
    };
    if slots
        .moderation_current_preview(&digest, scope)
        .await
        .ok()
        .flatten()
        .as_ref()
        != Some(&cover)
    {
        return deny(StatusCode::NOT_FOUND);
    }
    image(bytes)
}
