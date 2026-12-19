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
use tor_accounts::services::security::{generate_session_token, session_token_digest};
use tor_recommendations::domain::{
    exposure::ExposureError,
    flow_engine::reading_session::grant::{GrantReply, GrantRequest},
};

pub(crate) use tor_recommendations::domain::flow_engine::reading_session::grant::ReadingSource;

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

/// Trusted response extension. No value is accepted from a request body,
/// and none of these scopes can grant access to text.
#[derive(Clone)]
pub(crate) struct ScopedReading {
    pub(crate) edition: i64,
    pub(crate) binding: Option<[u8; 32]>,
    pub(crate) source: ReadingSource,
}

#[derive(Clone)]
pub(crate) struct ScopedReadingDelivery(pub(crate) ScopedReading);

impl From<ReadingPage> for ScopedReading {
    fn from(page: ReadingPage) -> Self {
        Self {
            edition: page.edition,
            binding: Some(page.binding),
            source: ReadingSource::Current,
        }
    }
}

/// Place only on a successful, exact source response, after the reader
/// authority checked access and selected the immutable edition. The JS
/// consumes the opaque offer after validating and rendering the bytes.
pub(crate) fn delivered(
    mut response: Response,
    edition: i64,
    binding: Option<[u8; 32]>,
    source: ReadingSource,
) -> Response {
    if response.status() == StatusCode::OK && edition > 0 && source.guest() == binding.is_none() {
        response
            .extensions_mut()
            .insert(ScopedReadingDelivery(ScopedReading {
                edition,
                binding,
                source,
            }));
    }
    response
}

fn guest_binding(token: &str) -> [u8; 32] {
    session_token_digest(&format!("tor.flow.guest.v1:{token}"))
}

/// One ephemeral token per anonymous render; never the existing visitor
/// cookie, never a new persistent cookie, fingerprint or account mapping.
fn signed_offer(state: &Runtime, page: ScopedReading) -> Option<(String, Option<String>)> {
    let keys = state.compact.as_ref()?.reading_keys()?;
    let (binding, guest) = match (page.source, page.binding) {
        (ReadingSource::Guest, None) => {
            let token = generate_session_token();
            (guest_binding(&token), Some(token))
        }
        (ReadingSource::Guest, Some(_)) | (_, None) => return None,
        (_, Some(binding)) => (binding, None),
    };
    let offer = keys.reading_offer_for(
        page.edition,
        state.gate.epoch()?,
        binding,
        time::OffsetDateTime::now_utc().unix_timestamp(),
        page.source,
    )?;
    Some((URL_SAFE_NO_PAD.encode(offer), guest))
}

pub(super) fn delivery_headers(
    state: &Runtime,
    page: ScopedReading,
    headers: &mut HeaderMap,
) -> bool {
    let Some((offer, guest)) = signed_offer(state, page) else {
        return false;
    };
    let Ok(mut value) = axum::http::HeaderValue::from_str(&offer) else {
        return false;
    };
    value.set_sensitive(true);
    headers.insert("x-tor-reading-offer", value);
    if let Some(guest) = guest {
        let Ok(mut value) = axum::http::HeaderValue::from_str(&guest) else {
            return false;
        };
        value.set_sensitive(true);
        headers.insert("x-tor-reading-guest", value);
    }
    true
}

pub(super) fn marker(state: &Runtime, page: ScopedReading) -> Option<String> {
    let (offer, guest) = signed_offer(state, page)?;
    let guest = guest.map_or_else(String::new, |token| format!(" data-flow-guest=\"{token}\""));
    Some(format!(
        concat!(
            "<meta name=\"tor-reading-offer\" content=\"{}\"{}>",
            "<script defer src=\"/assets/flow-observations.js?reading=3\" integrity=\"{}\"></script>"
        ),
        offer,
        guest,
        super::client::reading_integrity()
    ))
}

/// Do not turn a failed or changed authenticated session into a guest.
/// Anonymous packets have a separate, signed render binding in memory
/// and must come from an exact same-origin browser request.
pub(super) fn binding(
    state: &Runtime,
    headers: &HeaderMap,
) -> Result<([u8; 32], bool), ExposureError> {
    if let Some(raw) = headers.get("x-tor-reading-guest") {
        if headers.get_all("x-tor-reading-guest").iter().count() != 1
            || crate::auth_cookies::cookie_value(headers, state.cookies.session_name()).is_some()
            || headers.get(header::ORIGIN).and_then(|v| v.to_str().ok())
                != Some(state.cookies.origin.as_str())
        {
            return Err(ExposureError::Forbidden);
        }
        let token = raw.to_str().map_err(|_| ExposureError::Forbidden)?;
        if !crate::auth_cookies::valid_token(token)
            || URL_SAFE_NO_PAD
                .decode(token)
                .ok()
                .is_none_or(|bytes| bytes.len() != 32)
        {
            return Err(ExposureError::Forbidden);
        }
        return Ok((guest_binding(token), true));
    }
    let token = state
        .cookies
        .session_token(headers)
        .ok_or(ExposureError::Forbidden)?;
    Ok((session_token_digest(&token), false))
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
    let (binding, guest) = binding(state, headers)?;
    // Start and renew lock and authorize the live login inside the
    // publication transaction. Avoid a second pool checkout for roles.
    // Forget bypasses publication checks and needs its own live login.
    if !guest && matches!(request, GrantRequest::Forget(_)) {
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
        .reading_permission_scoped(&keys, binding, state.gate.epoch(), request, guest)
        .await
}

/// Retry only a known rolled-back lock attempt. The caller retains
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
        || (!headers.contains_key("x-tor-reading-guest")
            && !headers
                .get("x-csrf-token")
                .and_then(|value| value.to_str().ok())
                .is_some_and(|csrf| state.cookies.valid_csrf(headers, csrf)))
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
