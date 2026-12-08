//! Internal readiness-gated runner. One source attempt at a time per process.
use super::{GuestPrefixConsumer, GuestPrefixWorkerOutcome, PgGuestPrefix};
use crate::worker_runtime::{self, Outcome, Worker};
use std::{sync::Arc, time::Duration};
use tokio::task::JoinHandle;
use tor_books::repositories::{guest_prefix::GuestPrefixCheckpointOutcome, PgCatalog};
use tor_contracts::paid_delivery::VerifiedChapterSourcePort;
use tor_storage::services::free_chapter::FreeChapterStore;

/// Start only from the process entry point after listener/provider readiness.
/// The existing server lifecycle aborts and joins this task after HTTP drains.
/// Cancellation never synthesizes a delivery receipt or advances a cursor:
/// the persisted leases recover incomplete work on another process/restart.
pub fn start_verified<S: FreeChapterStore + Send + Sync + 'static>(
    catalog: &PgCatalog,
    store: S,
    bucket: String,
) -> JoinHandle<()> {
    start_inner(catalog, store, bucket, None)
}

/// Use the same lease consumer and sweep for encrypted editions.
pub fn start_verified_with_encrypted<S: FreeChapterStore + Send + Sync + 'static>(
    catalog: &PgCatalog,
    store: S,
    bucket: String,
    encrypted: Arc<dyn VerifiedChapterSourcePort>,
) -> JoinHandle<()> {
    start_inner(catalog, store, bucket, Some(encrypted))
}

fn start_inner<S: FreeChapterStore + Send + Sync + 'static>(
    catalog: &PgCatalog,
    store: S,
    bucket: String,
    encrypted: Option<Arc<dyn VerifiedChapterSourcePort>>,
) -> JoinHandle<()> {
    let repo = PgGuestPrefix::new(catalog.pool());
    let consumer = GuestPrefixConsumer::new(catalog);
    worker_runtime::started(Worker::GuestPrefix);
    tokio::spawn(async move {
        loop {
            let cycle = worker_runtime::cycle(Worker::GuestPrefix);
            let outcome = tokio::time::timeout(
                Duration::from_secs(30),
                async {
                    match encrypted.as_deref() {
                        Some(source) => consumer
                            .run_one_verified_with_encrypted(&store, &bucket, source)
                            .await,
                        None => consumer.run_one_verified(&store, &bucket).await,
                    }
                },
            )
            .await;
            let (delay, result) = match outcome {
                Ok(Ok(GuestPrefixWorkerOutcome::Idle)) => {
                    // Drain due work before adding a new bounded catalog page.
                    // Retry-only rows are not busy-spun; PgOutbox owns backoff.
                    match tokio::time::timeout(
                        Duration::from_secs(10),
                        repo.checkpoint_sweep_step(),
                    )
                    .await
                    {
                        Ok(Ok(GuestPrefixCheckpointOutcome::Advanced { .. })) => {
                            (Duration::from_secs(1), Outcome::Progress)
                        }
                        Ok(Ok(_)) => (Duration::from_secs(2), Outcome::Idle),
                        Err(_) => {
                            tracing::warn!("AUTH-READ sweep unavailable; checkpoint retained");
                            (Duration::from_secs(5), Outcome::Timeout)
                        }
                        Ok(Err(_)) => {
                            tracing::warn!("AUTH-READ sweep unavailable; checkpoint retained");
                            (Duration::from_secs(5), Outcome::Failure)
                        }
                    }
                }
                Ok(Ok(GuestPrefixWorkerOutcome::DeadLetter)) => {
                    tracing::warn!("AUTH-READ guest-prefix task dead-lettered");
                    (Duration::from_secs(1), Outcome::Failure)
                }
                Ok(Ok(GuestPrefixWorkerOutcome::RetryScheduled)) => {
                    (Duration::from_millis(250), Outcome::Retry)
                }
                Ok(Ok(GuestPrefixWorkerOutcome::Stale)) => {
                    (Duration::from_millis(250), Outcome::Idle)
                }
                Ok(Ok(_)) => (Duration::from_millis(250), Outcome::Progress),
                Err(_) => {
                    tracing::warn!("AUTH-READ consumer unavailable; lease retry pending");
                    (Duration::from_secs(5), Outcome::Timeout)
                }
                Ok(Err(_)) => {
                    tracing::warn!("AUTH-READ consumer unavailable; lease retry pending");
                    (Duration::from_secs(5), Outcome::Failure)
                }
            };
            cycle.finish(result);
            tokio::time::sleep(delay).await;
        }
    })
}
