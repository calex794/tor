//! Separately supervised trial projection: never retires the legacy collector.
use std::time::Duration;
use tokio::{sync::oneshot, task::JoinHandle};
use tor_recommendations::{domain::exposure::ExposureError, repositories::exposure::PgFlowEngine};

const GRACE_MS: i64 = 30_000;
const BUSY: Duration = Duration::from_millis(5);
const IDLE: Duration = Duration::from_millis(150);
const BACKOFF: Duration = Duration::from_secs(1);
const STEP_LIMIT: Duration = Duration::from_secs(2);
const DRAIN_LIMIT: Duration = Duration::from_secs(6);
const PRUNE_PERIOD: Duration = Duration::from_secs(60);

pub struct CompactWorker {
    stop: oneshot::Sender<()>,
    task: JoinHandle<bool>,
}

impl CompactWorker {
    pub(super) fn spawn(store: PgFlowEngine, shadow: bool) -> Self {
        let (stop, signal) = oneshot::channel();
        let task = tokio::spawn(run(store, signal, shadow));
        Self { stop, task }
    }

    pub(super) fn abort(self) {
        self.task.abort();
    }

    /// The admission endpoint and renderer must both have stopped accepting work.
    /// A timeout, SQL error, process loss or uncertain journal reports false, never empty.
    pub async fn shutdown_after_http_drained(self) -> bool {
        let Self { stop, mut task } = self;
        if stop.send(()).is_err() {
            return false;
        }
        match tokio::time::timeout(DRAIN_LIMIT + STEP_LIMIT, &mut task).await {
            Ok(Ok(drained)) => drained,
            _ => {
                task.abort();
                false
            }
        }
    }
}

async fn run(store: PgFlowEngine, mut signal: oneshot::Receiver<()>, shadow: bool) -> bool {
    let mut pause = Duration::ZERO;
    let mut next_prune = tokio::time::Instant::now();
    let mut next_reading = next_prune;
    loop {
        tokio::select! {
            biased;
            request = &mut signal => return request.is_ok() && (!shadow || drain(&store).await),
            () = tokio::time::sleep(pause) => {}
        }
        if !shadow {
            pause = match tokio::time::timeout(STEP_LIMIT, store.maintain_reading_sessions()).await
            {
                Ok(Ok((0, 0))) => PRUNE_PERIOD,
                Ok(Ok(_)) => IDLE,
                _ => BACKOFF,
            };
            continue;
        }
        pause = match tokio::time::timeout(STEP_LIMIT, step(&store)).await {
            Ok(Ok(true)) => BUSY,
            Ok(Ok(false)) => IDLE,
            _ => BACKOFF,
        };
        if tokio::time::Instant::now() >= next_reading {
            let delay =
                match tokio::time::timeout(STEP_LIMIT, store.maintain_reading_sessions()).await {
                    Ok(Ok((0, 0))) => PRUNE_PERIOD,
                    Ok(Ok(_)) => IDLE,
                    _ => {
                        tracing::warn!("FLOW reading session cleanup incomplete");
                        PRUNE_PERIOD
                    }
                };
            next_reading = tokio::time::Instant::now() + delay;
        }
        if tokio::time::Instant::now() >= next_prune {
            if !matches!(
                tokio::time::timeout(STEP_LIMIT, store.prune_hourly()).await,
                Ok(Ok(_))
            ) {
                tracing::warn!("FLOW compact shadow hourly cleanup incomplete");
            }
            next_prune = tokio::time::Instant::now() + PRUNE_PERIOD;
        }
    }
}

async fn step(store: &PgFlowEngine) -> Result<bool, ExposureError> {
    let projected = store.project_next().await?;
    let reaped = store.reap_next(GRACE_MS).await?;
    Ok(projected || reaped)
}

async fn drain(store: &PgFlowEngine) -> bool {
    tokio::time::timeout(DRAIN_LIMIT, async {
        loop {
            let attempt = async {
                if store.project_next().await? {
                    return Ok(false);
                }
                store.projection_is_clear().await
            };
            if matches!(
                tokio::time::timeout(STEP_LIMIT, attempt).await,
                Ok(Ok(true))
            ) {
                return true;
            }
            tokio::time::sleep(BUSY).await;
        }
    })
    .await
    .unwrap_or(false)
}
