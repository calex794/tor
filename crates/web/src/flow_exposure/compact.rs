//! Compact trial transport. Legacy JSON remains authoritative and independent.
use super::Runtime;
use crate::auth_cookies::private_response;
use axum::{
    body::Bytes,
    extract::{FromRequest, Request},
    http::{HeaderMap, StatusCode},
    response::Response,
};
use std::{sync::Arc, time::Duration};
use tokio::sync::Notify;
use tor_accounts::{repositories::PgAccounts, services::security::session_token_digest};
use tor_contracts::exposure::CardObservation;
use tor_recommendations::{
    domain::{
        exposure::ExposureError,
        flow_engine::{
            heartbeat,
            wire::MAX_FRAME_BYTES,
            witness::{Keyring, Tag},
        },
    },
    repositories::exposure::{EngineReceipt, PgFlowEngine, RegistrationProbe},
};

#[cfg(feature = "test-flow-deferred")]
const DEFERRED_VERSION: u8 = 3;

#[cfg(feature = "test-flow-deferred")]
pub(super) fn deferred_fixture_enabled(state: &Runtime) -> bool {
    state.compact_only
        && std::env::var("GITHUB_ACTIONS").as_deref() == Ok("true")
        && std::env::var("TOR_TEST_FLOW_DEFERRED").as_deref() == Ok("1")
}

pub(super) const MEDIA_TYPE: &str = "application/octet-stream";

#[derive(Clone)]
pub(super) struct Collector {
    store: PgFlowEngine,
    keys: Arc<Keyring>,
    editorial_enabled: bool,
    heartbeat_enabled: bool,
    wake: Arc<Notify>,
}

impl Collector {
    pub(super) fn new(accounts: &PgAccounts, keys: Keyring, editorial_enabled: bool) -> Self {
        Self {
            store: PgFlowEngine::new(accounts.pool().clone()),
            keys: Arc::new(keys),
            editorial_enabled,
            heartbeat_enabled: false,
            wake: Arc::new(Notify::new()),
        }
    }

    pub(super) fn enable_heartbeat(&mut self) {
        self.heartbeat_enabled = true;
    }

    pub(super) fn heartbeat_enabled(&self) -> bool {
        self.heartbeat_enabled
    }

    pub(super) fn store(&self) -> PgFlowEngine {
        self.store.clone()
    }

    pub(super) fn wake(&self) -> Arc<Notify> {
        Arc::clone(&self.wake)
    }

    #[cfg(feature = "test-flow-deferred")]
    pub(super) fn issue_deferred_marker(
        &self,
        cards: &[CardObservation],
        epoch: i64,
    ) -> Option<Vec<u8>> {
        let issued = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?;
        let issued_ms = i64::try_from(issued.as_millis()).ok()?;
        tor_recommendations::domain::flow_engine::witness::deferred::issue(
            &self.keys, epoch, issued_ms, cards,
        )
    }

    pub(super) async fn register(
        &self,
        cards: &[CardObservation],
        legacy: Option<&[Tag]>,
        epoch: i64,
        probe: Option<&RegistrationProbe>,
    ) -> Result<Tag, ExposureError> {
        let result = match legacy {
            Some(legacy) => {
                self.store
                    .register_linked_probed(
                        &self.keys,
                        cards,
                        epoch,
                        self.editorial_enabled,
                        legacy,
                        probe,
                    )
                    .await
            }
            None => {
                self.store
                    .register_unlinked_probed(
                        &self.keys,
                        cards,
                        epoch,
                        self.editorial_enabled,
                        probe,
                    )
                    .await
            }
        };
        if result.is_ok() {
            self.wake.notify_one();
        }
        result
    }
}

pub(super) async fn event(state: &Runtime, headers: &HeaderMap, request: Request) -> Response {
    let Some(collector) = state.compact.as_ref() else {
        return private_response(StatusCode::UNSUPPORTED_MEDIA_TYPE, &[]);
    };
    let bytes = match Bytes::from_request(request, state).await {
        Ok(bytes) => bytes,
        Err(error) => return private_response(error.status(), &[]),
    };
    #[cfg(feature = "test-flow-deferred")]
    let max_frame = if bytes.first() == Some(&DEFERRED_VERSION) {
        if !deferred_fixture_enabled(state) {
            return private_response(StatusCode::UNSUPPORTED_MEDIA_TYPE, &[]);
        }
        1 + tor_recommendations::domain::flow_engine::witness::deferred::MAX_SUBMISSION_BYTES
    } else {
        MAX_FRAME_BYTES
    };
    #[cfg(not(feature = "test-flow-deferred"))]
    let max_frame = MAX_FRAME_BYTES;
    if bytes.len() > max_frame {
        return private_response(StatusCode::PAYLOAD_TOO_LARGE, &[]);
    }
    if bytes.first() == Some(&heartbeat::VERSION) {
        if !collector.heartbeat_enabled {
            return private_response(StatusCode::UNSUPPORTED_MEDIA_TYPE, &[]);
        }
        let Some(epoch) = state.gate.epoch() else {
            state.compact_failure();
            return private_response(StatusCode::SERVICE_UNAVAILABLE, &[]);
        };
        let outcome = tokio::time::timeout(
            Duration::from_millis(950),
            collector
                .store
                .append_heartbeat(&collector.keys, &bytes, epoch),
        )
        .await;
        let status = match outcome {
            Ok(Ok(_)) => StatusCode::NO_CONTENT,
            Ok(Err(ExposureError::Invalid)) => StatusCode::BAD_REQUEST,
            Ok(Err(ExposureError::TooEarly | ExposureError::Missing)) => StatusCode::TOO_EARLY,
            Ok(Err(ExposureError::Expired)) => StatusCode::GONE,
            Ok(Err(ExposureError::Forbidden)) => StatusCode::FORBIDDEN,
            _ => StatusCode::SERVICE_UNAVAILABLE,
        };
        if status == StatusCode::SERVICE_UNAVAILABLE {
            state.compact_failure();
        }
        return private_response(status, &[]);
    }
    let mut phase = "gate";
    let outcome = tokio::time::timeout(
        Duration::from_millis(950),
        append(state, collector, headers, &bytes, &mut phase),
    )
    .await;
    if super::compact_render::diagnostic_enabled() {
        let reason = match &outcome {
            Err(_) => Some("deadline"),
            Ok(Err(ExposureError::Unavailable)) => Some("unavailable"),
            Ok(Err(ExposureError::Capacity)) => Some("capacity"),
            Ok(Err(ExposureError::Contended)) => Some("contended"),
            _ => None,
        };
        if let Some(reason) = reason {
            eprintln!("compact collector unavailable phase={phase} reason={reason}");
        }
    }
    let status = match outcome {
        Ok(Ok(EngineReceipt::Stored(_))) => {
            collector.wake.notify_one();
            StatusCode::NO_CONTENT
        }
        Ok(Ok(EngineReceipt::Existing(_))) => StatusCode::NO_CONTENT,
        Ok(Ok(EngineReceipt::Conflict)) => StatusCode::CONFLICT,
        Ok(Err(ExposureError::Invalid)) => StatusCode::BAD_REQUEST,
        Ok(Err(ExposureError::Missing | ExposureError::TooEarly)) => StatusCode::TOO_EARLY,
        Ok(Err(ExposureError::Expired)) => StatusCode::GONE,
        Ok(Err(ExposureError::Forbidden)) => StatusCode::FORBIDDEN,
        _ => StatusCode::SERVICE_UNAVAILABLE,
    };
    // A transient admission failure is recorded as incomplete coverage, not
    // a reason to disable a healthy lease. Shadow never changes legacy health.
    if status == StatusCode::SERVICE_UNAVAILABLE {
        state.compact_failure();
    }
    private_response(status, &[])
}

async fn append(
    state: &Runtime,
    collector: &Collector,
    headers: &HeaderMap,
    frame: &[u8],
    phase: &mut &'static str,
) -> Result<EngineReceipt, ExposureError> {
    let epoch = state.gate.epoch().ok_or(ExposureError::Unavailable)?;
    *phase = "session";
    let actor = match state.cookies.session_token(headers) {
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
    *phase = "journal";
    #[cfg(feature = "test-flow-deferred")]
    if frame.first() == Some(&DEFERRED_VERSION) {
        if !deferred_fixture_enabled(state) {
            return Err(ExposureError::Forbidden);
        }
        return collector
            .store
            .append_deferred_organic(&collector.keys, &frame[1..], actor, epoch)
            .await;
    }
    collector
        .store
        .append_shadow(
            &collector.keys,
            frame,
            actor,
            epoch,
            collector.editorial_enabled,
        )
        .await
}
