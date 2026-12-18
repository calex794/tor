//! Compact trial transport. Legacy JSON remains authoritative and independent.
use super::{reading::retry_contention, Runtime};
use crate::auth_cookies::private_response;
use axum::{
    body::Bytes,
    extract::{FromRequest, Request},
    http::{HeaderMap, StatusCode},
    response::Response,
};
use std::{sync::Arc, time::Duration};
use tor_accounts::{repositories::PgAccounts, services::security::session_token_digest};
use tor_contracts::exposure::CardObservation;
use tor_recommendations::{
    domain::{
        exposure::ExposureError,
        flow_engine::{
            heartbeat,
            reading_session::{grant::GrantKeyring, transport as reading_transport},
            wire::MAX_FRAME_BYTES,
            witness::{Keyring, Tag},
        },
    },
    repositories::exposure::{EngineReceipt, PgFlowEngine},
};

pub(super) const MEDIA_TYPE: &str = "application/octet-stream";

#[derive(Clone)]
pub(super) struct Collector {
    store: PgFlowEngine,
    keys: Arc<Keyring>,
    editorial_enabled: bool,
    heartbeat_enabled: bool,
    pub(super) shadow: bool,
}

impl Collector {
    pub(super) fn new(accounts: &PgAccounts, keys: Keyring, editorial_enabled: bool) -> Self {
        Self {
            store: PgFlowEngine::new(accounts.pool().clone()),
            keys: Arc::new(keys),
            editorial_enabled,
            heartbeat_enabled: false,
            shadow: true,
        }
    }

    pub(super) fn enable_heartbeat(&mut self) {
        self.heartbeat_enabled = true;
    }

    pub(super) fn heartbeat_enabled(&self) -> bool {
        self.heartbeat_enabled
    }

    pub(super) fn reading_keys(&self) -> Option<GrantKeyring> {
        self.keys.reading_grants()
    }

    pub(super) fn store(&self) -> PgFlowEngine {
        self.store.clone()
    }

    pub(super) async fn register(
        &self,
        cards: &[CardObservation],
        legacy: &[Tag],
        epoch: i64,
    ) -> Result<Tag, ExposureError> {
        self.store
            .register_linked(&self.keys, cards, epoch, self.editorial_enabled, legacy)
            .await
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
    if bytes.len() > MAX_FRAME_BYTES {
        return private_response(StatusCode::PAYLOAD_TOO_LARGE, &[]);
    }
    // V3 has a distinct grant scope and must never reach card admission.
    if bytes.first() == Some(&reading_transport::VERSION) {
        let Some(packets) = reading_transport::decode_batch(&bytes) else {
            return private_response(StatusCode::BAD_REQUEST, &[]);
        };
        let outcome = tokio::time::timeout(
            Duration::from_millis(950),
            retry_contention(|| append_reading(state, collector, headers, &packets)),
        )
        .await;
        let status = match outcome {
            Ok(Ok(_)) => StatusCode::NO_CONTENT,
            Ok(Err(ExposureError::Invalid)) => StatusCode::BAD_REQUEST,
            Ok(Err(ExposureError::Forbidden | ExposureError::Missing)) => StatusCode::FORBIDDEN,
            Ok(Err(ExposureError::TooEarly)) => StatusCode::TOO_EARLY,
            Ok(Err(ExposureError::Expired)) => StatusCode::GONE,
            Ok(Err(ExposureError::Capacity)) => StatusCode::TOO_MANY_REQUESTS,
            _ => StatusCode::SERVICE_UNAVAILABLE,
        };
        return private_response(status, &[]);
    }
    if !collector.shadow {
        return private_response(StatusCode::UNSUPPORTED_MEDIA_TYPE, &[]);
    }
    if bytes.first() == Some(&heartbeat::VERSION) {
        if !collector.heartbeat_enabled {
            return private_response(StatusCode::UNSUPPORTED_MEDIA_TYPE, &[]);
        }
        let Some(epoch) = state.gate.epoch() else {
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
        return private_response(status, &[]);
    }
    let outcome = tokio::time::timeout(
        Duration::from_millis(950),
        append(state, collector, headers, &bytes),
    )
    .await;
    let status = match outcome {
        Ok(Ok(EngineReceipt::Stored(_) | EngineReceipt::Existing(_))) => StatusCode::NO_CONTENT,
        Ok(Ok(EngineReceipt::Conflict)) => StatusCode::CONFLICT,
        Ok(Err(ExposureError::Invalid)) => StatusCode::BAD_REQUEST,
        Ok(Err(ExposureError::Missing | ExposureError::TooEarly)) => StatusCode::TOO_EARLY,
        Ok(Err(ExposureError::Expired)) => StatusCode::GONE,
        Ok(Err(ExposureError::Forbidden)) => StatusCode::FORBIDDEN,
        _ => StatusCode::SERVICE_UNAVAILABLE,
    };
    // A compact rejection, timeout or DB failure must not disable the old gate.
    private_response(status, &[])
}

async fn append(
    state: &Runtime,
    collector: &Collector,
    headers: &HeaderMap,
    frame: &[u8],
) -> Result<EngineReceipt, ExposureError> {
    let epoch = state.gate.epoch().ok_or(ExposureError::Unavailable)?;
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

// Login is only the transient, independent binding. This path cannot
// mint a grant or start a session. No account ID enters the FLOW store.
async fn append_reading(
    state: &Runtime,
    collector: &Collector,
    headers: &HeaderMap,
    packets: &[reading_transport::SignedFrame],
) -> Result<(u64, u64), ExposureError> {
    let token = state
        .cookies
        .session_token(headers)
        .ok_or(ExposureError::Forbidden)?;
    let epoch = state.gate.epoch().ok_or(ExposureError::Unavailable)?;
    let binding = session_token_digest(&token);
    state
        .accounts
        .active_session_user(&binding)
        .await
        .map_err(|_| ExposureError::Unavailable)?
        .ok_or(ExposureError::Forbidden)?;
    let keys = collector
        .keys
        .reading_grants()
        .ok_or(ExposureError::Unavailable)?;
    collector
        .store
        .append_reading_batch(&keys, binding, epoch, packets)
        .await
}
