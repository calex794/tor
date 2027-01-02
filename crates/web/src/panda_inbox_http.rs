//! Private Panda routes. Never merge this router into the public site.
use axum::{
    body::to_bytes,
    extract::{Request, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    routing::post,
    Router,
};
use std::{sync::Arc, time::Duration};
use tokio::sync::Semaphore;
use tor_ingest::{
    domain::{
        panda_admin_test::Target,
        panda_delivery::Operation,
        panda_inbox::{credential_digest, InboxError, MAX_HTTP_BODY},
    },
    services::panda_inbox::PandaInbox,
};

pub(crate) fn configured_target() -> Option<Target> {
    if std::env::var("TOR_PANDA_ADMIN_TEST_WEB_ENABLED").as_deref() != Ok("1") {
        return None;
    }
    Target::new(
        std::env::var("TOR_PANDA_ADMIN_TEST_WEB_BOT_ID")
            .ok()?
            .parse()
            .ok()?,
        std::env::var("TOR_PANDA_ADMIN_TEST_WEB_CHAT_ID")
            .ok()?
            .parse()
            .ok()?,
    )
    .ok()
}

#[derive(Clone)]
struct InboxState {
    service: PandaInbox,
    permits: Arc<Semaphore>,
}

#[derive(Clone, Copy)]
enum Route {
    Claim,
    Commit,
    Delivery(Operation),
}

pub fn private_router(service: PandaInbox) -> Router {
    Router::new()
        .route("/internal/panda/v1/inbox/claim", post(claim))
        .route("/internal/panda/v1/inbox/commit", post(commit))
        .route("/internal/panda/v1/delivery/claim", post(delivery_claim))
        .route("/internal/panda/v1/delivery/begin", post(delivery_begin))
        .route("/internal/panda/v1/delivery/record", post(delivery_record))
        .with_state(InboxState {
            service,
            permits: Arc::new(Semaphore::new(2)),
        })
}

async fn claim(State(state): State<InboxState>, request: Request) -> Response {
    handle(state, request, Route::Claim).await
}

async fn commit(State(state): State<InboxState>, request: Request) -> Response {
    handle(state, request, Route::Commit).await
}

async fn delivery_claim(State(state): State<InboxState>, request: Request) -> Response {
    handle(state, request, Route::Delivery(Operation::Claim)).await
}

async fn delivery_begin(State(state): State<InboxState>, request: Request) -> Response {
    handle(state, request, Route::Delivery(Operation::Begin)).await
}

async fn delivery_record(State(state): State<InboxState>, request: Request) -> Response {
    handle(state, request, Route::Delivery(Operation::Record)).await
}

async fn handle(state: InboxState, request: Request, route: Route) -> Response {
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
        let limit = match route {
            Route::Commit => MAX_HTTP_BODY,
            Route::Claim => 1024,
            Route::Delivery(_) => 4096,
        };
        let bytes = to_bytes(request.into_body(), limit)
            .await
            .map_err(|_| InboxError::Invalid)?;
        let body = serde_json::from_slice(&bytes).map_err(|_| InboxError::Invalid)?;
        let value = match route {
            Route::Commit => state
                .service
                .commit(&digest, principal, &body)
                .await?
                .json(),
            Route::Claim => state.service.claim(&digest, principal, &body).await?.json(),
            Route::Delivery(operation) => {
                state
                    .service
                    .delivery(&digest, principal, operation, &body)
                    .await?
            }
        };
        Ok::<_, InboxError>(value)
    })
    .await;
    let mut response = match outcome {
        Ok(Ok(value)) => axum::Json(value).into_response(),
        Ok(Err(InboxError::Unauthorized)) => StatusCode::UNAUTHORIZED.into_response(),
        Ok(Err(InboxError::Conflict)) => StatusCode::CONFLICT.into_response(),
        Ok(Err(InboxError::Invalid)) => StatusCode::BAD_REQUEST.into_response(),
        _ => StatusCode::SERVICE_UNAVAILABLE.into_response(),
    };
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    response
}
