//! After-listener polling of the shared outbox; never starts from test router construction.
use std::time::Duration;
use tokio::time::{interval, MissedTickBehavior};
use tor_social::repositories::notifications::PgNotifications;
use tor_web::worker_runtime::{self, Outcome, Worker};

pub fn start(repo: PgNotifications) -> tokio::task::JoinHandle<()> {
    worker_runtime::started(Worker::SocialNotifications);
    tokio::spawn(async move {
        let mut tick = interval(Duration::from_secs(5));
        tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
        loop {
            tick.tick().await;
            let cycle = worker_runtime::cycle(Worker::SocialNotifications);
            let fanout = repo.fanout_chapter_releases(16).await;
            if let Err(error) = &fanout {
                tracing::warn!(?error, "S058 chapter release fanout unavailable");
            }
            let delivered = repo.deliver_pending(50).await;
            if let Err(error) = &delivered {
                // No user ID, message body, profile name or event payload in logs.
                tracing::warn!(?error, "on-site social notification delivery unavailable");
            }
            cycle.finish(match (fanout, delivered) {
                (Ok(0), Ok(0)) => Outcome::Idle,
                (Ok(_), Ok(_)) => Outcome::Pending,
                _ => Outcome::Failure,
            });
        }
    })
}
