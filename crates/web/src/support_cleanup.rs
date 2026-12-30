use tor_support::repositories::postgres::PgSupport;
use tor_web::worker_runtime::{self, Outcome, Worker};
pub fn start(repo: PgSupport) -> tokio::task::JoinHandle<()> {
    worker_runtime::started(Worker::SupportCleanup);
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(3600));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tick.tick().await;
            // Bounded hourly maintenance, no full-table synchronous page scan.
            let cycle = worker_runtime::cycle(Worker::SupportCleanup);
            cycle.finish(match repo.cleanup_expired(200).await {
                Ok(0) => Outcome::Idle,
                Ok(_) => Outcome::Progress,
                Err(_) => {
                    tracing::warn!("support expiry cleanup unavailable");
                    Outcome::Failure
                }
            });
        }
    })
}
