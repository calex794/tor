//! F-05 / S008: explicit chapter completion in the no-JavaScript reader.
//! A bookmark, chapter GET, or a save at the beginning never proves completion.
use super::{deny, session_security::activity_cookies, session_user, AuthState};
use crate::auth_cookies::private_response;
use axum::{
    extract::{Form, Path, State},
    http::{HeaderMap, StatusCode},
    response::{Redirect, Response},
};
use serde::Deserialize;
use tor_reading::{
    domain::renderer::valid_reader_length,
    services::{progress::ReadingPlace, sync::SyncError},
};
use tor_recommendations::repositories::RankingStoreError;

#[derive(Deserialize)]
pub(super) struct CompleteChapterForm {
    csrf_token: String,
    version_id: u64,
    block_index: i32,
    char_offset: i32,
    expected_revision: i64,
}

fn status(error: SyncError) -> StatusCode {
    match error {
        SyncError::Invalid => StatusCode::BAD_REQUEST,
        SyncError::NotFound => StatusCode::NOT_FOUND,
        SyncError::Conflict => StatusCode::CONFLICT,
        SyncError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
    }
}

pub(super) async fn complete(
    State(state): State<AuthState>,
    Path(id): Path<u64>,
    headers: HeaderMap,
    Form(form): Form<CompleteChapterForm>,
) -> Response {
    if !state.cookies.same_origin(&headers) || !state.cookies.valid_csrf(&headers, &form.csrf_token)
    {
        return deny(StatusCode::FORBIDDEN);
    }
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(error) => return deny(error),
    };
    // Use the same currently published, readable free edition as /read/{id}.
    let Some(token) = state.cookies.session_token(&headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    let digest = tor_accounts::services::security::session_token_digest(&token);
    let chapter = match state
        .reader
        .public_chapter_for_session(id, Some(&digest))
        .await
    {
        Ok(Some(chapter)) if valid_reader_length(&chapter.body_markdown) => chapter,
        Ok(Some(_)) => return deny(StatusCode::PAYLOAD_TOO_LARGE),
        Ok(None) => return deny(StatusCode::NOT_FOUND),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    if chapter.version_id != form.version_id {
        return deny(StatusCode::CONFLICT);
    }
    let place = ReadingPlace {
        block_index: form.block_index,
        char_offset: form.char_offset,
    };
    let (Ok(chapter_id), Ok(version_id)) = (i64::try_from(id), i64::try_from(form.version_id))
    else {
        return deny(StatusCode::NOT_FOUND);
    };
    match state
        .sync
        .free_source_position(chapter_id, version_id, place)
        .await
    {
        Ok((true, true)) => (),
        Ok(_) => return deny(StatusCode::BAD_REQUEST),
        Err(error) => return deny(status(error)),
    }
    match state
        .sync
        .save_free_for_session(
            actor,
            chapter_id,
            version_id,
            place,
            form.expected_revision,
            Some(&digest),
        )
        .await
    {
        Ok(_) => {
            // The C fact and outbox are already committed. Make the ranking
            // immediately visible when possible; the worker retries failures.
            if let Ok(Some(event_id)) = state.sync.completion_event_id(actor, chapter_id).await {
                match state.rankings.accept_completed_chapter(&event_id).await {
                    Ok(_) | Err(RankingStoreError::Conflict) => {}
                    Err(_) => tracing::warn!("ranking delivery queued after completed chapter"),
                }
                if state
                    .achievements
                    .accept_completed_chapter(&event_id)
                    .await
                    .is_err()
                {
                    tracing::warn!("achievement delivery queued after completed chapter");
                }
            }
            // The enhanced bottom link waits for this same committed write.
            // Avoid following a redirect and recording an extra chapter open.
            if headers
                .get("x-reader-navigation")
                .is_some_and(|v| v == "next")
            {
                return private_response(
                    StatusCode::NO_CONTENT,
                    &activity_cookies(&state, &headers).await,
                );
            }
            // Keep the reader at the chapter they actually finished. On the
            // current frontier the now-eligible continuation request appears
            // immediately below the completion confirmation; rankings remain
            // available through an explicit link, not an involuntary detour.
            private_response(
                Redirect::to(&format!("/read/{id}#continuation")),
                &activity_cookies(&state, &headers).await,
            )
        }
        Err(error) => deny(status(error)),
    }
}
