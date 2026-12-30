use super::Runtime;
use crate::auth_cookies::private_response;
use axum::{
    extract::{FromRequest, Request, State},
    http::{header, HeaderMap, StatusCode},
    response::Response,
    Json,
};
use std::{sync::atomic::Ordering, time::Duration};
use tor_accounts::services::security::session_token_digest;
use tor_recommendations::domain::exposure::{ExposureError, ObservationEvent};

pub(super) async fn event(
    State(state): State<Runtime>,
    headers: HeaderMap,
    request: Request,
) -> Response {
    if !state.cookies.same_origin(&headers)
        || headers
            .get("x-tor-observation")
            .and_then(|h| h.to_str().ok())
            != Some("1")
    {
        return private_response(StatusCode::FORBIDDEN, &[]);
    }
    if headers
        .get(header::CONTENT_TYPE)
        .and_then(|h| h.to_str().ok())
        == Some(super::compact::MEDIA_TYPE)
    {
        return super::compact::event(&state, &headers, request).await;
    }
    if headers
        .get(header::CONTENT_TYPE)
        .and_then(|h| h.to_str().ok())
        == Some(super::reading::MEDIA_TYPE)
    {
        return super::reading::event(&state, &headers, request).await;
    }
    if state.compact_only {
        return private_response(StatusCode::UNSUPPORTED_MEDIA_TYPE, &[]);
    }
    let event = match Json::<ObservationEvent>::from_request(request, &state).await {
        Ok(Json(event)) => event,
        Err(error) => return private_response(error.status(), &[]),
    };
    // CI-only fixed labels; never log proof, actor, card or request data.
    let diagnostic_started =
        super::compact_render::diagnostic_enabled().then(std::time::Instant::now);
    let mut phase = "validate";
    let work = async {
        event.validate()?;
        phase = "gate";
        let epoch = state.gate.epoch().ok_or(ExposureError::Unavailable)?;
        phase = "describe";
        let context = state.store.describe(&event.proof).await?;
        phase = "editorial_guard";
        if context.card.editorial.is_some() {
            let Some(guard) = state.guard.as_ref() else {
                return Err(ExposureError::Forbidden);
            };
            if !guard
                .allowed(&context.card)
                .await
                .map_err(|_| ExposureError::Unavailable)?
            {
                return Err(ExposureError::Forbidden);
            }
        }
        phase = "session";
        let actor = match state.cookies.session_token(&headers) {
            Some(token) => Some(
                state
                    .accounts
                    .active_session_user(&session_token_digest(&token))
                    .await
                    .map_err(|_| ExposureError::Unavailable)?
                    .ok_or(ExposureError::Forbidden)?,
            ),
            None => None,
        };
        phase = "record";
        state
            .store
            .record_in_epoch(&event, &context, actor, epoch)
            .await
    };
    let outcome = tokio::time::timeout(Duration::from_millis(950), work).await;
    // A rolled-back hourly row lock timeout is one failed callback, not proof
    // that the PostgreSQL-backed worker epoch itself has retired. Preserve
    // HTTP 503 and the failed counter, but keep the live issuance lease.
    let hourly_contention = matches!(&outcome, Ok(Err(ExposureError::Contended)));
    let status = match &outcome {
        Ok(Ok(_)) => StatusCode::NO_CONTENT,
        Ok(Err(ExposureError::Invalid)) => StatusCode::BAD_REQUEST,
        // Missing may be an issuance queue race. The client retries only a fixed number of times.
        Ok(Err(ExposureError::Missing | ExposureError::TooEarly)) => StatusCode::TOO_EARLY,
        Ok(Err(ExposureError::Expired)) => StatusCode::GONE,
        Ok(Err(ExposureError::Forbidden)) => StatusCode::FORBIDDEN,
        _ => StatusCode::SERVICE_UNAVAILABLE,
    };
    if status == StatusCode::SERVICE_UNAVAILABLE {
        if let Some(started) = diagnostic_started {
            let reason = match &outcome {
                Err(_) => "deadline",
                Ok(Err(ExposureError::Contended)) => "contended",
                Ok(Err(ExposureError::Unavailable)) => "unavailable",
                Ok(Err(ExposureError::Capacity)) => "capacity",
                _ => "other",
            };
            eprintln!(
                "FLOW_LEGACY_CALLBACK_UNAVAILABLE phase={phase} reason={reason} kind={:?} elapsed_ms={}",
                event.kind,
                started.elapsed().as_millis()
            );
        }
        if !hourly_contention {
            state.gate.disable();
        }
        state.counters.failed.fetch_add(1, Ordering::Release);
    }
    private_response(status, &[])
}
