use super::compact_config::Mode;
use super::{ObservationCollector, Runtime};
use axum::{http::Uri, Router};
use tokio::task::JoinHandle;
use tor_accounts::repositories::PgAccounts;

/// Public AUTH=0 installations without an origin remain uninstrumented. The
/// authenticated production branch already validates this same origin in main.
pub async fn start(app: Router, accounts: Option<PgAccounts>) -> (Router, Option<JoinHandle<()>>) {
    let (app, collector) = start_inner(app, accounts, false).await;
    (app, collector.map(|c| c.join))
}

pub async fn start_managed(
    app: Router,
    accounts: Option<PgAccounts>,
) -> (Router, Option<ObservationCollector>) {
    start_inner(app, accounts, true).await
}

async fn start_inner(
    app: Router,
    accounts: Option<PgAccounts>,
    managed: bool,
) -> (Router, Option<ObservationCollector>) {
    let Some(accounts) = accounts else {
        return (app, None);
    };
    let Ok(origin) = std::env::var("TOR_PUBLIC_ORIGIN") else {
        return (app, None);
    };
    let Ok(uri) = origin.parse::<Uri>() else {
        return (app, None);
    };
    let local = matches!(uri.host(), Some("localhost" | "127.0.0.1"));
    if !(uri.scheme_str() == Some("https") || uri.scheme_str() == Some("http") && local)
        || uri.authority().is_none_or(|a| a.as_str().contains('@'))
        || uri.path_and_query().is_some_and(|p| p.as_str() != "/")
        || origin.ends_with('/')
    {
        return (app, None);
    }
    let secure = origin.starts_with("https://");
    let guard = crate::editorial_http::observation_guard(&accounts);
    let (mut runtime, mut worker) = Runtime::new(accounts, origin, secure, Some(guard));
    let mode = match super::compact_config::mode_from_env() {
        Ok(mode) => mode,
        Err(()) => {
            runtime.disable_legacy();
            tracing::warn!("FLOW mode invalid; observations disabled");
            return (runtime.attach_routes(app), None);
        }
    };
    if mode == Mode::Compact {
        runtime.disable_legacy();
        worker.legacy_enabled = false;
        worker.health = worker.health.clone().with_compact_health();
        if !managed {
            return (runtime.attach_routes(app), None);
        }
    }
    let enabled = !std::env::var("TOR_FLOW_OBSERVATIONS_ENABLED")
        .is_ok_and(|v| matches!(v.as_str(), "0" | "false" | "off"));
    if !enabled
        || !worker.health.available().await
        || (worker.legacy_enabled && !worker.store.available().await)
    {
        return (runtime.attach_routes(app), None);
    }
    if managed {
        match super::compact_config::from_env(mode) {
            Ok(Some(keys)) => {
                let store = tor_recommendations::repositories::exposure::PgFlowEngine::new(
                    runtime.accounts.pool().clone(),
                );
                if store.available().await {
                    runtime = runtime.with_compact_policy(keys, crate::editorial_http::enabled());
                    if mode == Mode::Compact
                        && let Some(key) = super::compact_config::reach_key()
                    {
                        runtime = runtime.with_account_reach(key).await;
                    }
                    if (mode == Mode::Compact
                        || std::env::var("TOR_FLOW_HEARTBEAT_SHADOW_ENABLED").as_deref() == Ok("1"))
                        && let Some(collector) = runtime.compact.as_mut()
                    {
                        collector.enable_heartbeat();
                    }
                } else {
                    tracing::warn!("FLOW compact schema unavailable");
                }
            }
            Ok(None) => {
                let store = tor_recommendations::repositories::exposure::PgFlowEngine::new(
                    runtime.accounts.pool().clone(),
                );
                if store.reading_available().await
                    && let Some(keys) = super::compact_config::reading_keys()
                {
                    let mut collector =
                        super::compact::Collector::new(&runtime.accounts, keys, false);
                    collector.cards_enabled = false;
                    runtime.compact = Some(collector);
                }
            }
            Err(()) => {
                tracing::warn!("FLOW compact configuration invalid");
            }
        }
    }
    if mode == Mode::Compact && runtime.compact.is_none() {
        // Never silently fall back to per-card writes when standalone is selected.
        return (runtime.attach_routes(app), None);
    }
    if worker.prepare().await.is_err() {
        return (runtime.attach_routes(app), None);
    }
    let compact = runtime.spawn_compact_worker();
    let mut collector = worker.spawn_managed();
    collector.compact = compact;
    (runtime.attach(app), Some(collector))
}
