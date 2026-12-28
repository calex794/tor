//! Anonymous per-card observation wiring. Issuance never blocks an HTML response.
use crate::auth_cookies::CookiePolicy;
use axum::{
    extract::DefaultBodyLimit,
    middleware,
    routing::{get, post},
    Extension, Router,
};
use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc,
};
use std::time::Instant;
use tokio::sync::mpsc;
use tor_accounts::repositories::PgAccounts;
use tor_contracts::exposure::{CardObservation, EditorialObservationGuard, ObservationIssuer};
use tor_recommendations::{
    domain::exposure::IssuedObservation,
    repositories::exposure::{PgExposure, PgExposureHealth},
};
mod bootstrap;
mod client;
mod compact;
mod compact_config;
mod compact_render;
mod compact_worker;
mod control;
mod gate;
mod ingest;
pub use compact_worker::CompactWorker;
pub use control::ObservationCollector;
use gate::Gate;
pub use gate::QueueProbe;
mod reach_report;
mod reading;
pub(crate) use reading::{
    delivered, ReadingDelivery, ReadingPage, ReadingSource, ScopedReading, ScopedReadingDelivery,
};
mod render;
mod report;
mod session_report;
mod shadow_report;
mod worker;
pub use bootstrap::{start, start_managed};
pub use worker::Worker;

/// Every live consumer selects the same explicit observation authority.
/// Invalid configuration must not silently activate legacy policy inputs.
pub(crate) fn configured_read_store(store: PgExposure) -> PgExposure {
    use compact_config::Mode;
    store.with_compact_reads(!matches!(
        compact_config::mode_from_env(),
        Ok(Mode::Legacy | Mode::Shadow)
    ))
}

#[derive(Default)]
struct Counters {
    queued: AtomicU64,
    dropped: AtomicU64,
    persisted: AtomicU64,
    failed: AtomicU64,
    settled: AtomicU64,
}
#[derive(Clone, Copy, Debug)]
pub struct QueueSnapshot {
    pub ready: bool,
    pub queued: u64,
    pub dropped: u64,
    pub persisted: u64,
    pub failed: u64,
}
impl Counters {
    fn snapshot(&self) -> QueueSnapshot {
        QueueSnapshot {
            ready: false,
            queued: self.queued.load(Ordering::Relaxed),
            dropped: self.dropped.load(Ordering::Relaxed),
            persisted: self.persisted.load(Ordering::Relaxed),
            failed: self.failed.load(Ordering::Relaxed),
        }
    }
}
struct Issuer {
    sender: mpsc::Sender<IssuedObservation>,
    counters: Arc<Counters>,
    gate: Arc<Gate>,
}
impl ObservationIssuer for Issuer {
    fn issue(&self, card: CardObservation) -> Option<String> {
        if self.gate.epoch().is_none() {
            self.counters.dropped.fetch_add(1, Ordering::Release);
            return None;
        }
        let (proof, item) = tor_recommendations::services::exposure::issue(card).ok()?;
        match self.sender.try_reserve() {
            Ok(permit) => {
                if self.gate.epoch().is_none() {
                    self.counters.dropped.fetch_add(1, Ordering::Release);
                    return None;
                }
                // The queue target includes a producer paused before send.
                self.counters.queued.fetch_add(1, Ordering::Release);
                permit.send(item);
                Some(proof)
            }
            Err(_) => {
                self.counters.dropped.fetch_add(1, Ordering::Release);
                None
            }
        }
    }
}
struct DisabledIssuer;

impl ObservationIssuer for DisabledIssuer {
    fn issue(&self, _card: CardObservation) -> Option<String> {
        None
    }
}

#[derive(Clone)]
pub struct Runtime {
    session_cache: Arc<session_report::Cache>,
    accounts: PgAccounts,
    cookies: CookiePolicy,
    store: PgExposure,
    compact: Option<compact::Collector>,
    compact_only: bool,
    issuer: Arc<dyn ObservationIssuer>,
    counters: Arc<Counters>,
    guard: Option<Arc<dyn EditorialObservationGuard>>,
    gate: Arc<Gate>,
}
impl Runtime {
    /// Construction does not spawn tasks. Start the returned worker once in main/tests.
    pub fn new(
        accounts: PgAccounts,
        origin: String,
        secure: bool,
        guard: Option<Arc<dyn EditorialObservationGuard>>,
    ) -> (Self, Worker) {
        let store = PgExposure::new(accounts.pool().clone());
        let (sender, receiver) = mpsc::channel(1024);
        let counters = Arc::new(Counters::default());
        let gate = Arc::new(Gate::default());
        let health = PgExposureHealth::new(accounts.pool().clone());
        let issuer = Arc::new(Issuer {
            sender,
            counters: counters.clone(),
            gate: gate.clone(),
        });
        (
            Self {
                session_cache: Arc::default(),
                accounts,
                cookies: CookiePolicy { origin, secure },
                store: store.clone(),
                compact: None,
                compact_only: false,
                issuer,
                counters: counters.clone(),
                guard,
                gate: gate.clone(),
            },
            Worker {
                store,
                receiver,
                counters,
                gate,
                health,
                constructed: Instant::now(),
                legacy_enabled: true,
                epoch: None,
                registration: None,
                replace: true,
                pending: None,
            },
        )
    }
    /// Explicit opt-in; legacy JSON remains the authoritative source.
    #[must_use]
    pub fn with_compact_engine(
        self,
        keys: tor_recommendations::domain::flow_engine::witness::Keyring,
    ) -> Self {
        self.with_compact_policy(keys, true)
    }

    fn with_compact_policy(
        mut self,
        keys: tor_recommendations::domain::flow_engine::witness::Keyring,
        editorial_enabled: bool,
    ) -> Self {
        self.compact = Some(compact::Collector::new(
            &self.accounts,
            keys,
            editorial_enabled && self.guard.is_some(),
        ));
        self
    }

    /// Standalone compact observations with a separate, operator-gated key.
    /// No policy or an expired lease keeps the existing exact-only path.
    pub async fn with_account_reach(
        mut self,
        key: tor_recommendations::domain::flow_engine::audience::AccountReachKey,
    ) -> Self {
        if self.compact.is_some() {
            self.disable_legacy();
            if let Some(collector) = self.compact.as_mut() {
                collector.configure_reach(key).await;
            }
        }
        self
    }

    // Standalone mode never exposes a legacy issuer, even before readiness.
    fn disable_legacy(&mut self) {
        self.compact_only = true;
        self.store = self.store.clone().with_compact_reads(true);
        self.issuer = Arc::new(DisabledIssuer);
    }

    fn compact_failure(&self) {
        if self.compact_only {
            self.counters.failed.fetch_add(1, Ordering::Release);
        }
    }

    /// The caller owns lifecycle and drains HTTP before stopping this worker.
    pub fn spawn_compact_worker(&self) -> Option<CompactWorker> {
        self.compact.as_ref().map(|collector| {
            CompactWorker::spawn(
                collector.store(),
                tor_commerce::repositories::book_sales::PgBookSales::new(
                    self.accounts.pool().clone(),
                ),
                tor_reading::repositories::audience::PgAudience::new(self.accounts.pool().clone()),
                collector.wake(),
                self.compact_only.then(|| Arc::clone(&self.counters)),
                collector.cards_enabled,
            )
        })
    }

    pub fn issuer(&self) -> Arc<dyn ObservationIssuer> {
        self.issuer.clone()
    }
    pub fn queue_snapshot(&self) -> QueueSnapshot {
        self.probe().snapshot()
    }
    pub fn probe(&self) -> QueueProbe {
        QueueProbe {
            counters: self.counters.clone(),
            gate: self.gate.clone(),
        }
    }
    pub fn attach(self, app: Router) -> Router {
        let issuer = self.issuer();
        let compact_only = self.compact_only;
        let state = Some(self.clone());
        let app = self
            .attach_routes(app)
            .layer(middleware::from_fn_with_state(state, client::append_script));
        if compact_only {
            app
        } else {
            app.layer(Extension(issuer))
        }
    }
    /// Historical reports survive an intentionally disabled or unavailable collector.
    pub fn attach_routes(self, app: Router) -> Router {
        app.merge(crate::ril::instrument_additional(
            Router::new()
                .route(
                    "/api/v1/flow/observations",
                    post(ingest::event).layer(DefaultBodyLimit::max(4096)),
                )
                .route("/assets/flow-observations.js", get(client::script))
                .route("/odmen/audience/exposure", get(report::page))
                .with_state(self),
        ))
    }
}

/// Called only inside trusted Rust renderers, never by parsing author HTML.
pub(crate) fn attributes(issuer: Option<&dyn ObservationIssuer>, card: CardObservation) -> String {
    issuer
        .and_then(|issuer| issuer.issue(card))
        .filter(|proof| crate::auth_cookies::valid_token(proof))
        .map(|proof| format!(" data-flow-proof=\"{proof}\""))
        .unwrap_or_default()
}
