//! Reading commands are distinct from binary evidence and JSON card events.
use super::Runtime;
use crate::auth_cookies::private_response;
use axum::{
    extract::{FromRequest, Request},
    http::{header, HeaderMap, StatusCode},
    response::Response,
    Json,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use serde::Deserialize;
use std::time::Duration;
use tor_accounts::services::security::session_token_digest;
use tor_recommendations::domain::{
    exposure::ExposureError,
    flow_engine::reading_session::grant::{GrantReply, GrantRequest},
};

pub(super) const MEDIA_TYPE: &str = "application/vnd.tor.reading+json";

#[derive(Clone)]
pub(crate) struct ReadingPage {
    pub(crate) edition: i64,
    pub(crate) binding: [u8; 32],
}

// Only the existing FREE open confirmation endpoint produces this
// extension. A bodyless reader shell must not create one.
#[derive(Clone)]
pub(crate) struct ReadingDelivery(pub(crate) ReadingPage);

pub(super) fn offer(state: &Runtime, page: ReadingPage) -> Option<String> {
    let keys = state.compact.as_ref()?.reading_keys()?;
    let offer = keys.reading_offer(
        page.edition,
        state.gate.epoch()?,
        page.binding,
        time::OffsetDateTime::now_utc().unix_timestamp(),
    )?;
    Some(URL_SAFE_NO_PAD.encode(offer))
}

pub(super) fn marker(state: &Runtime, page: ReadingPage) -> Option<String> {
    Some(format!(
        concat!(
            "<meta name=\"tor-reading-offer\" content=\"{}\">",
            "<script defer src=\"/assets/flow-observations.js?reading=3\"></script>"
        ),
        offer(state, page)?
    ))
}

#[derive(Clone, Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
enum Command {
    Start { offer: String },
    Renew { grant: String },
    Forget { grant: String },
}

fn decode<const N: usize>(value: String) -> Result<[u8; N], ExposureError> {
    URL_SAFE_NO_PAD
        .decode(value)
        .ok()
        .and_then(|bytes| bytes.try_into().ok())
        .ok_or(ExposureError::Invalid)
}

async fn execute(
    state: &Runtime,
    headers: &HeaderMap,
    command: Command,
) -> Result<Option<GrantReply>, ExposureError> {
    let request = match command {
        Command::Start { offer } => GrantRequest::Start(decode(offer)?),
        Command::Renew { grant } => GrantRequest::Renew(decode(grant)?),
        Command::Forget { grant } => GrantRequest::Forget(decode(grant)?),
    };
    let token = state
        .cookies
        .session_token(headers)
        .ok_or(ExposureError::Forbidden)?;
    let binding = session_token_digest(&token);
    // Start and renew lock and authorize the live login inside the
    // publication transaction. Avoid a second pool checkout for roles.
    // Forget bypasses publication checks and needs its own live login.
    if matches!(request, GrantRequest::Forget(_)) {
        state
            .accounts
            .active_session_user(&binding)
            .await
            .map_err(|_| ExposureError::Unavailable)?
            .ok_or(ExposureError::Forbidden)?;
    }
    let collector = state.compact.as_ref().ok_or(ExposureError::Unavailable)?;
    let keys = collector.reading_keys().ok_or(ExposureError::Unavailable)?;
    collector
        .store()
        .reading_permission(&keys, binding, state.gate.epoch(), request)
        .await
}

/// Retry only a rolled-back session lock attempt. The caller retains
/// the single 950ms budget across authentication, backoff and all attempts.
pub(super) async fn retry_contention<T, F, Fut>(mut work: F) -> Result<T, ExposureError>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Result<T, ExposureError>>,
{
    for delay in [10, 30] {
        match work().await {
            Err(ExposureError::Contended) => tokio::time::sleep(Duration::from_millis(delay)).await,
            result => return result,
        }
    }
    work().await
}

pub(super) async fn event(state: &Runtime, headers: &HeaderMap, request: Request) -> Response {
    if state.compact.is_none() {
        return private_response(StatusCode::UNSUPPORTED_MEDIA_TYPE, &[]);
    }
    if !headers.contains_key(header::ORIGIN)
        || !headers
            .get("x-csrf-token")
            .and_then(|value| value.to_str().ok())
            .is_some_and(|csrf| state.cookies.valid_csrf(headers, csrf))
    {
        return private_response(StatusCode::FORBIDDEN, &[]);
    }
    let Ok(Json(command)) = Json::<Command>::from_request(request, state).await else {
        return private_response(StatusCode::BAD_REQUEST, &[]);
    };
    let work = retry_contention(|| execute(state, headers, command.clone()));
    let status = match tokio::time::timeout(Duration::from_millis(950), work).await {
        Ok(Ok(Some(reply))) => {
            let body = serde_json::json!({
                "grant": URL_SAFE_NO_PAD.encode(reply.tag),
                "issued_at": reply.issued_at,
                "server_time_ms": reply.server_time_ms,
                "expires_at": reply.expires_at,
            });
            return private_response(Json(body), &[]);
        }
        Ok(Ok(None)) => StatusCode::NO_CONTENT,
        Ok(Err(ExposureError::Forbidden)) => StatusCode::FORBIDDEN,
        Ok(Err(ExposureError::Invalid)) => StatusCode::BAD_REQUEST,
        Ok(Err(ExposureError::Expired)) => StatusCode::GONE,
        Ok(Err(ExposureError::Capacity)) => StatusCode::TOO_MANY_REQUESTS,
        _ => StatusCode::SERVICE_UNAVAILABLE,
    };
    private_response(status, &[])
}
