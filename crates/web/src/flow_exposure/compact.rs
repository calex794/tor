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
use tokio::sync::Notify;
use tor_accounts::{repositories::PgAccounts, services::security::session_token_digest};
use tor_contracts::exposure::CardObservation;
use tor_recommendations::{
    domain::{
        exposure::ExposureError,
        flow_engine::{
            audience::AccountReachKey,
            heartbeat,
            reading_session::{grant::GrantKeyring, transport as reading_transport},
            wire::MAX_FRAME_BYTES,
            witness::{Keyring, Tag},
        },
    },
    repositories::exposure::{EngineReceipt, PgFlowEngine, RegistrationProbe},
};

pub(super) const MEDIA_TYPE: &str = "application/octet-stream";

#[derive(Clone)]
pub(super) struct Collector {
    store: PgFlowEngine,
    keys: Arc<Keyring>,
    editorial_enabled: bool,
    heartbeat_enabled: bool,
    wake: Arc<Notify>,
    // True for both shadow and standalone card modes; false for reading-only.
    pub(super) cards_enabled: bool,
}

impl Collector {
    pub(super) fn new(accounts: &PgAccounts, keys: Keyring, editorial_enabled: bool) -> Self {
        Self {
            store: PgFlowEngine::new(accounts.pool().clone()),
            keys: Arc::new(keys),
            editorial_enabled,
            heartbeat_enabled: false,
            wake: Arc::new(Notify::new()),
            cards_enabled: true,
        }
    }

    pub(super) async fn configure_reach(&mut self, key: AccountReachKey) {
        self.store = self.store.clone().with_account_reach(key);
        if self.store.refresh_reach().await.is_err() {
            tracing::warn!("FLOW account reach unavailable");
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

    pub(super) fn wake(&self) -> Arc<Notify> {
        Arc::clone(&self.wake)
    }

    pub(super) async fn register(
        &self,
        cards: &[CardObservation],
        legacy: Option<&[Tag]>,
        actor: Option<i64>,
        epoch: i64,
        probe: Option<&RegistrationProbe>,
    ) -> Result<Tag, ExposureError> {
        let result = match (legacy, actor) {
            (None, Some(actor)) => {
                self.store
                    .register_account_page(
                        &self.keys,
                        cards,
                        epoch,
                        self.editorial_enabled,
                        probe,
                        actor,
                    )
                    .await
            }
            (Some(legacy), _) => {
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
            (None, None) => {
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
    if !collector.cards_enabled {
        return private_response(StatusCode::UNSUPPORTED_MEDIA_TYPE, &[]);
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
    // Same signed frame and sequence. Retry only a known pre-write lock
    // rollback, within the caller's existing 950ms request budget.
    retry_contention(|| {
        collector.store.append_shadow(
            &collector.keys,
            frame,
            actor,
            epoch,
            collector.editorial_enabled,
        )
    })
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
    let (binding, guest) = super::reading::binding(state, headers)?;
    let epoch = state.gate.epoch().ok_or(ExposureError::Unavailable)?;
    if !guest {
        state
            .accounts
            .active_session_user(&binding)
            .await
            .map_err(|_| ExposureError::Unavailable)?
            .ok_or(ExposureError::Forbidden)?;
    }
    let keys = collector
        .keys
        .reading_grants()
        .ok_or(ExposureError::Unavailable)?;
    collector
        .store
        .append_scoped_reading_batch(&keys, binding, epoch, packets, guest)
        .await
}
