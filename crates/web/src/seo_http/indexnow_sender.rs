//! One separately approved egress cycle within the existing managed task.
use super::{indexnow_key, indexnow_projection::active_scope, reader_activity::READERS};
use crate::worker_runtime::{self, Outcome, Worker};
use tor_search::{
    domain::indexnow::IndexNowResponse,
    repositories::indexnow_client::IndexNowClient,
    services::indexnow::dispatch_one,
    PgSearch,
};

fn enabled() -> bool {
    std::env::var("TOR_INDEXNOW_SEND_ENABLED").as_deref() == Ok("1")
}

pub(super) fn record_unavailable() {
    worker_runtime::record_startup(Worker::IndexNowSender, !enabled(), false, false);
}

pub(super) fn prepare() -> Option<IndexNowClient> {
    if !enabled() {
        return None;
    }
    let Some((origin, key)) = indexnow_key::configured_key() else {
        worker_runtime::record_startup(Worker::IndexNowSender, false, false, false);
        return None;
    };
    let Ok(client) = IndexNowClient::new(origin, &key) else {
        worker_runtime::record_startup(Worker::IndexNowSender, false, true, false);
        return None;
    };
    worker_runtime::started(Worker::IndexNowSender);
    Some(client)
}

pub(super) async fn tick(search: &PgSearch, configured: Option<i64>, client: &IndexNowClient) {
    let cycle = worker_runtime::cycle(Worker::IndexNowSender);
    let outcome = if !enabled() || indexnow_key::configured_key().is_none() {
        Outcome::Idle
    } else if !search.seo_sweep_has_capacity() || READERS.concurrent() {
        Outcome::Pending
    } else {
        match active_scope(search, configured).await {
            Ok(Some(scope)) => match dispatch_one(search, client, scope).await {
                Ok(report) => match report.response {
                    Some(IndexNowResponse::Accepted) if report.settled > 0 => Outcome::Progress,
                    Some(IndexNowResponse::Accepted) => Outcome::Pending,
                    Some(IndexNowResponse::Rejected(_)) => Outcome::Failure,
                    Some(_) => Outcome::Retry,
                    None if report.claimed > 0 => Outcome::Pending,
                    None => Outcome::Idle,
                },
                Err(_) => Outcome::Failure,
            },
            Ok(None) => Outcome::Idle,
            Err(_) => Outcome::Failure,
        }
    };
    cycle.finish(outcome);
}
