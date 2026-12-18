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
    let enabled = !std::env::var("TOR_FLOW_OBSERVATIONS_ENABLED")
        .is_ok_and(|v| matches!(v.as_str(), "0" | "false" | "off"));
    if !enabled || !worker.store.available().await || !worker.health.available().await {
        return (runtime.attach_routes(app), None);
    }
    if worker.prepare().await.is_err() {
        return (runtime.attach_routes(app), None);
    }
    if managed {
        match super::compact_config::from_env() {
            Ok(Some(keys)) => {
                let store = tor_recommendations::repositories::exposure::PgFlowEngine::new(
                    runtime.accounts.pool().clone(),
                );
                if store.available().await {
                    runtime = runtime.with_compact_policy(keys, crate::editorial_http::enabled());
                    if std::env::var("TOR_FLOW_HEARTBEAT_SHADOW_ENABLED").as_deref() == Ok("1")
                        && let Some(collector) = runtime.compact.as_mut()
                    {
                        collector.enable_heartbeat();
                    }
                } else {
                    tracing::warn!("FLOW compact shadow schema unavailable; legacy remains active");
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
                    collector.shadow = false;
                    runtime.compact = Some(collector);
                }
            }
            Err(()) => {
                tracing::warn!("FLOW compact shadow configuration invalid; legacy remains active");
            }
        }
    }
    let compact = runtime.spawn_compact_worker();
    let mut collector = worker.spawn_managed();
    collector.compact = compact;
    (runtime.attach(app), Some(collector))
}
