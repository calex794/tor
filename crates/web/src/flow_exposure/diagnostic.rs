//! Evidence-only pool split with the existing three-connection total budget.
use super::{Counters, Worker};
use sqlx::{PgPool, postgres::PgPoolOptions};
use std::sync::{OnceLock, atomic::{AtomicU64, Ordering}};
use std::time::Duration;
use tor_books::repositories::PgCatalog;
use tor_recommendations::{domain::exposure::ExposureError, repositories::exposure::{PgExposure, PgExposureHealth}};

const DSN: &str = "postgresql://tor_app:tor-load-ci-app@127.0.0.1:5432/tor_ci";
static MODE: OnceLock<Option<&'static str>> = OnceLock::new();

pub(super) fn mode() -> Option<&'static str> {
    *MODE.get_or_init(|| {
        if std::env::var("GITHUB_ACTIONS").as_deref() != Ok("true")
            || std::env::var("GITHUB_EVENT_NAME").as_deref() != Ok("pull_request")
            || std::env::var("GITHUB_REPOSITORY").as_deref() != Ok("calex794/tor")
            || std::env::var("GITHUB_HEAD_REF").as_deref() != Ok("i/tor-home-flow-pool-01")
            || std::env::var("DATABASE_URL").as_deref() != Ok(DSN)
            || std::env::var("TOR_CI_HOME_RANK_SUSTAINED").as_deref() != Ok("1")
            || std::env::var("TOR_FLOW_OBSERVATIONS_ENABLED").as_deref() != Ok("1")
        {
            return None;
        }
        match std::env::var("TOR_CI_FLOW_POOL").as_deref() {
            Ok("shared") => Some("shared"),
            Ok("split") => Some("split"),
            _ => None,
        }
    })
}

async fn restricted_pool(max: u32) -> Result<PgPool, sqlx::Error> {
    let pool = PgPoolOptions::new()
        .max_connections(max)
        .acquire_timeout(Duration::from_secs(5))
        .connect(DSN)
        .await?;
    let role: String = sqlx::query_scalar("SELECT current_user").fetch_one(&pool).await?;
    if role != "tor_app" {
        return Err(sqlx::Error::Protocol("wrong CI role".into()));
    }
    Ok(pool)
}

/// Outside the exact guarded CI branch, use the unmodified normal constructor.
pub async fn connect_catalog_for_pool_ci(url: &str) -> Result<PgCatalog, sqlx::Error> {
    if url == DSN && mode() == Some("split") {
        let catalog = PgCatalog::new(restricted_pool(2).await?);
        catalog.probe().await?;
        eprintln!("HOME_FLOW_POOL split foreground=2 worker=1 total=3");
        return Ok(catalog);
    }
    let catalog = PgCatalog::connect(url).await?;
    if mode() == Some("shared") {
        eprintln!("HOME_FLOW_POOL shared foreground=3 worker=0 total=3");
    }
    Ok(catalog)
}

pub(super) async fn split_worker_pool(worker: &mut Worker) -> Result<(), sqlx::Error> {
    if mode() == Some("split") {
        let pool = restricted_pool(1).await?;
        worker.store = PgExposure::new(pool.clone());
        worker.health = PgExposureHealth::new(pool);
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct BatchCounters {
    submitted: AtomicU64,
    capacity: AtomicU64,
    timeout: AtomicU64,
    unavailable: AtomicU64,
    gate_closed: AtomicU64,
    short_ack: AtomicU64,
}
impl BatchCounters {
    pub(super) fn record(
        &self,
        outcome: &Option<Result<Result<i64, ExposureError>, tokio::time::error::Elapsed>>,
        submitted: u64,
    ) {
        if mode().is_none() {
            return;
        }
        self.submitted.fetch_add(submitted, Ordering::Relaxed);
        let (counter, lost) = match outcome {
            None => (&self.gate_closed, submitted),
            Some(Err(_)) => (&self.timeout, submitted),
            Some(Ok(Err(ExposureError::Capacity))) => (&self.capacity, submitted),
            Some(Ok(Err(_))) => (&self.unavailable, submitted),
            Some(Ok(Ok(n))) => {
                let ack = u64::try_from(*n).ok().filter(|n| *n <= submitted).unwrap_or(0);
                (&self.short_ack, submitted - ack)
            }
        };
        counter.fetch_add(lost, Ordering::Relaxed);
    }

    pub(super) fn emit(&self, phase: &str, counters: &Counters) {
        if mode().is_none() {
            return;
        }
        let snapshot = counters.snapshot();
        eprintln!(
            "HOME_FLOW_BATCH {phase} queued={} dropped={} persisted={} failed={} submitted={} capacity={} timeout={} unavailable={} gate_closed={} short_ack={}",
            snapshot.queued, snapshot.dropped, snapshot.persisted, snapshot.failed,
            self.submitted.load(Ordering::Relaxed), self.capacity.load(Ordering::Relaxed),
            self.timeout.load(Ordering::Relaxed), self.unavailable.load(Ordering::Relaxed),
            self.gate_closed.load(Ordering::Relaxed), self.short_ack.load(Ordering::Relaxed),
        );
    }
}
