//! I/F handoff: bounded delivery of C's already committed completion facts.
//! The general G dispatcher may replace the poller; receipt keys are stable.
use crate::worker_runtime::{self, Outcome, Worker};
use std::time::Duration;
use tokio::time::{interval, MissedTickBehavior};
use tor_recommendations::repositories::{PgRanking, RankingStoreError};

/// Starts after the HTTP listener has been bound and only in authenticated
/// PostgreSQL mode. One shared database pool, no separate migration access.
pub fn start_rankings_consumer(repo: PgRanking) -> tokio::task::JoinHandle<()> {
    worker_runtime::started(Worker::Ranking);
    tokio::spawn(async move {
        let mut tick = interval(Duration::from_secs(5));
        tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
        loop {
            tick.tick().await;
            let cycle = worker_runtime::cycle(Worker::Ranking);
            let ids = match repo.pending_completion_event_ids().await {
                Ok(ids) => ids,
                Err(error) => {
                    tracing::warn!(?error, "ranking completion polling unavailable");
                    cycle.finish(Outcome::Failure);
                    continue;
                }
            };
            let mut outcome = if ids.is_empty() {
                Outcome::Idle
            } else {
                // A delivered receipt may already exist; do not infer progress.
                Outcome::Pending
            };
            for id in ids {
                let accepted = repo.accept_completed_chapter(&id).await;
                match accepted {
                    Ok(_) | Err(RankingStoreError::Conflict) => {}
                    Err(error) => {
                        // Never log actor IDs, chapter bodies, or raw event payloads.
                        tracing::warn!(?error, "verified ranking completion delivery failed");
                        outcome = Outcome::Failure;
                    }
                }
            }
            cycle.finish(outcome);
        }
    })
}
