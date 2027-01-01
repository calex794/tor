//! Private Panda routes. Never merge this router into the public site.
use axum::{
    Router,
    body::to_bytes,
    extract::{Request, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
    routing::post,
};
use std::{sync::Arc, time::Duration};
use tokio::sync::Semaphore;
use tor_ingest::{
    domain::panda_inbox::{InboxError, MAX_HTTP_BODY, credential_digest},
    services::panda_inbox::PandaInbox,
};

const CLAIM: &str = "/internal/panda/v1/inbox/claim";
const COMMIT: &str = "/internal/panda/v1/inbox/commit";

#[derive(Clone)]
struct InboxState {
    service: PandaInbox,
    permits: Arc<Semaphore>,
}

pub fn private_router(service: PandaInbox) -> Router {
    Router::new()
        .route(CLAIM, post(claim))
        .route(COMMIT, post(commit))
        .with_state(InboxState {
            service,
            permits: Arc::new(Semaphore::new(2)),
        })
}

async fn claim(State(state): State<InboxState>, request: Request) -> Response {
    handle(state, request, false).await
}

async fn commit(State(state): State<InboxState>, request: Request) -> Response {
    handle(state, request, true).await
}

async fn handle(state: InboxState, request: Request, commit: bool) -> Response {
    // Refuse rather than enqueue requests when the private adapter is busy.
    let Ok(_permit) = state.permits.try_acquire() else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    let outcome = tokio::time::timeout(Duration::from_secs(4), async {
        let headers = request.headers();
        if headers.get_all(header::AUTHORIZATION).iter().count() != 1 {
            return Err(InboxError::Unauthorized);
        }
        let key = headers
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.strip_prefix("Bearer "))
            .ok_or(InboxError::Unauthorized)?;
        let digest = credential_digest(key)?;
        // Authenticate before reading any potentially large event batch.
        let principal = state.service.authenticate(&digest).await?;
        if headers
            .get(header::CONTENT_TYPE)
            .and_then(|value| value.to_str().ok())
            != Some("application/json")
        {
            return Err(InboxError::Invalid);
        }
        let limit = if commit { MAX_HTTP_BODY } else { 1024 };
        let bytes = to_bytes(request.into_body(), limit)
            .await
            .map_err(|_| InboxError::Invalid)?;
        let body = serde_json::from_slice(&bytes).map_err(|_| InboxError::Invalid)?;
        let cursor = if commit {
            state.service.commit(&digest, principal, &body).await?
        } else {
            state.service.claim(&digest, principal, &body).await?
        };
        Ok::<_, InboxError>(cursor.json())
    })
    .await;
    let mut response = match outcome {
        Ok(Ok(value)) => axum::Json(value).into_response(),
        Ok(Err(InboxError::Unauthorized)) => StatusCode::UNAUTHORIZED.into_response(),
        Ok(Err(InboxError::Conflict)) => StatusCode::CONFLICT.into_response(),
        Ok(Err(InboxError::Invalid)) => StatusCode::BAD_REQUEST.into_response(),
        _ => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    };
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, header::HeaderValue::from_static("no-store"));
    response
}
