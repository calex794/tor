//! F-12: existing PostgreSQL outbox, private badge delivery.
//! Failure never invalidates the already committed chapter completion.
use crate::worker_runtime::{self, Outcome, Worker};
use std::time::Duration;
use tokio::time::{interval, MissedTickBehavior};
use tor_recommendations::repositories::PgAchievements;

pub fn start_achievements_consumer(repo: PgAchievements) -> tokio::task::JoinHandle<()> {
    worker_runtime::started(Worker::Achievements);
    tokio::spawn(async move {
        let mut tick = interval(Duration::from_secs(5));
        tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
        loop {
            tick.tick().await;
            let cycle = worker_runtime::cycle(Worker::Achievements);
            let ids = match repo.pending_completion_event_ids().await {
                Ok(ids) => ids,
                Err(_) => {
                    tracing::warn!("achievement outbox polling unavailable");
                    cycle.finish(Outcome::Failure);
                    continue;
                }
            };
            let mut outcome = if ids.is_empty() {
                Outcome::Idle
            } else {
                Outcome::Pending
            };
            for id in ids {
                match repo.accept_completed_chapter(&id).await {
                    Ok(true) if outcome != Outcome::Failure => outcome = Outcome::Progress,
                    Ok(_) => {}
                    Err(_) => {
                        tracing::warn!("trusted reader achievement delivery remains queued");
                        outcome = Outcome::Failure;
                    }
                }
            }
            cycle.finish(outcome);
        }
    })
}
