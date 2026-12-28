//! Separately supervised trial projection: never retires the legacy collector.
use super::Counters;
use std::{
    sync::{atomic::Ordering, Arc},
    time::Duration,
};
use tokio::sync::Notify;
use tokio::{sync::oneshot, task::JoinHandle};
use tor_commerce::repositories::book_sales::PgBookSales;
use tor_reading::repositories::audience::PgAudience;
use tor_recommendations::{domain::exposure::ExposureError, repositories::exposure::PgFlowEngine};

const GRACE_MS: i64 = 30_000;
const BUSY: Duration = Duration::from_millis(5);
// Wake on durable admissions; poll as a recovery fallback, not a busy timer.
const IDLE: Duration = Duration::from_secs(1);
const BACKOFF: Duration = Duration::from_secs(1);
const STEP_LIMIT: Duration = Duration::from_secs(2);
const DRAIN_LIMIT: Duration = Duration::from_secs(6);
const PRUNE_PERIOD: Duration = Duration::from_secs(60);

pub struct CompactWorker {
    stop: oneshot::Sender<()>,
    task: JoinHandle<bool>,
}

impl CompactWorker {
    pub(super) fn spawn(
        store: PgFlowEngine,
        sales: PgBookSales,
        audience: PgAudience,
        wake: Arc<Notify>,
        health: Option<Arc<Counters>>,
        cards_enabled: bool,
    ) -> Self {
        let (stop, signal) = oneshot::channel();
        let task = tokio::spawn(run(
            store,
            sales,
            audience,
            signal,
            wake,
            health,
            cards_enabled,
        ));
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

#[derive(Clone, Copy)]
enum WaitState {
    Initial,
    Busy,
    HealthyIdle,
    ErrorBackoff,
}

impl WaitState {
    fn delay(self) -> Duration {
        match self {
            Self::Initial => Duration::ZERO,
            Self::Busy => BUSY,
            Self::HealthyIdle => IDLE,
            Self::ErrorBackoff => BACKOFF,
        }
    }
}

async fn wait_for_step(
    state: WaitState,
    stop: &mut oneshot::Receiver<()>,
    wake: &Notify,
) -> Option<bool> {
    tokio::select! {
        biased;
        request = stop => Some(request.is_ok()),
        () = tokio::time::sleep(state.delay()) => None,
        () = wake.notified(), if matches!(state, WaitState::HealthyIdle) => None,
    }
}

async fn run(
    store: PgFlowEngine,
    sales: PgBookSales,
    audience: PgAudience,
    mut signal: oneshot::Receiver<()>,
    wake: Arc<Notify>,
    health: Option<Arc<Counters>>,
    cards_enabled: bool,
) -> bool {
    if !cards_enabled {
        return run_reading_only(store, sales, audience, signal).await;
    }
    let mut state = WaitState::Initial;
    let mut next_reap = tokio::time::Instant::now();
    // Avoid a retention sweep competing with the first HTTP requests.
    let mut next_prune = tokio::time::Instant::now() + PRUNE_PERIOD;
    let mut next_reading = next_prune;
    let mut next_reach = next_prune;
    let mut quality = QualityWork::new();
    loop {
        if let Some(requested) = wait_for_step(state, &mut signal, &wake).await {
            return requested && drain(&store).await;
        }
        let reap_due = tokio::time::Instant::now() >= next_reap;
        match tokio::time::timeout(STEP_LIMIT, step(&store, reap_due)).await {
            Ok(Ok((projected, reaped))) => {
                state = if projected || reaped == Some(true) {
                    WaitState::Busy
                } else {
                    WaitState::HealthyIdle
                };
                if let Some(reaped) = reaped {
                    next_reap = tokio::time::Instant::now() + if reaped { BUSY } else { IDLE };
                }
            }
            _ => {
                if let Some(health) = health.as_ref() {
                    health.failed.fetch_add(1, Ordering::Release);
                }
                state = WaitState::ErrorBackoff;
                next_reap = tokio::time::Instant::now() + BACKOFF;
            }
        }
        if tokio::time::Instant::now() >= next_reading {
            next_reading = tokio::time::Instant::now() + maintain_reading(&store).await;
        }
        quality.tick(&store, &sales, &audience).await;
        if tokio::time::Instant::now() >= next_prune {
            if !matches!(
                tokio::time::timeout(STEP_LIMIT, store.prune_hourly()).await,
                Ok(Ok(_))
            ) {
                tracing::warn!("FLOW compact hourly cleanup incomplete");
            }
            next_prune = tokio::time::Instant::now() + PRUNE_PERIOD;
        }
        if tokio::time::Instant::now() >= next_reach {
            let pause = match tokio::time::timeout(STEP_LIMIT, async {
                store.refresh_reach().await?;
                store.prune_reach().await
            })
            .await
            {
                Ok(Ok(512)) => IDLE,
                Ok(Ok(_)) => PRUNE_PERIOD,
                _ => {
                    if let Some(health) = health.as_ref() {
                        health.failed.fetch_add(1, Ordering::Release);
                    }
                    tracing::warn!("FLOW account reach maintenance incomplete");
                    PRUNE_PERIOD
                }
            };
            next_reach = tokio::time::Instant::now() + pause;
        }
    }
}

// V3 admission commits before acknowledgement, so no separate reading
// queue needs to be drained. Reuse this worker in reading-only legacy mode.
async fn run_reading_only(
    store: PgFlowEngine,
    sales: PgBookSales,
    audience: PgAudience,
    mut signal: oneshot::Receiver<()>,
) -> bool {
    let mut pause = Duration::ZERO;
    let mut quality = QualityWork::new();
    let mut next_reading = tokio::time::Instant::now();
    loop {
        tokio::select! {
            biased;
            request = &mut signal => return request.is_ok(),
            () = tokio::time::sleep(pause) => {}
        }
        if tokio::time::Instant::now() >= next_reading {
            next_reading = tokio::time::Instant::now() + maintain_reading(&store).await;
        }
        quality.tick(&store, &sales, &audience).await;
        pause = IDLE;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Task {
    Refresh,
    Catalog,
    Prune,
    Finance,
    LayerFinance,
    Publication,
    Project,
}

struct QualityWork {
    turn: Task,
    after: (i64, i64),
    restart: tokio::time::Instant,
    next: tokio::time::Instant,
    refresh: tokio::time::Instant,
    catalog: tokio::time::Instant,
    catalog_period: usize,
    prune: tokio::time::Instant,
    finance: tokio::time::Instant,
    layer_finance: tokio::time::Instant,
    publication: tokio::time::Instant,
    publication_ago: i32,
}

impl QualityWork {
    fn new() -> Self {
        let next = tokio::time::Instant::now() + PRUNE_PERIOD;
        Self {
            turn: Task::Refresh,
            after: (0, 0),
            restart: next + PRUNE_PERIOD,
            next,
            refresh: next,
            catalog: next,
            catalog_period: 0,
            prune: next,
            finance: next,
            layer_finance: next,
            publication: next,
            publication_ago: 1,
        }
    }

    fn choose(&mut self, now: tokio::time::Instant) -> Task {
        // All optional maintenance shares the same permit. A large
        // midnight backlog cannot starve the other bounded tasks.
        loop {
            let task = self.turn;
            self.turn = match task {
                Task::Refresh => Task::Catalog,
                Task::Catalog => Task::Prune,
                Task::Prune => Task::Finance,
                Task::Finance => Task::LayerFinance,
                Task::LayerFinance => Task::Publication,
                Task::Publication => Task::Project,
                Task::Project => Task::Refresh,
            };
            match task {
                Task::Refresh if now >= self.refresh => return task,
                Task::Catalog if now >= self.catalog => return task,
                Task::Prune if now >= self.prune => return task,
                Task::Finance if now >= self.finance => return task,
                Task::LayerFinance if now >= self.layer_finance => return task,
                Task::Publication if now >= self.publication => return task,
                Task::Project => {
                    if now >= self.restart {
                        self.after = (0, 0);
                        self.restart = now + PRUNE_PERIOD;
                    }
                    return task;
                }
                _ => {}
            }
        }
    }

    async fn tick(&mut self, store: &PgFlowEngine, sales: &PgBookSales, audience: &PgAudience) {
        let now = tokio::time::Instant::now();
        if now < self.next {
            return;
        }
        self.next = now + BACKOFF;
        let (size, idle) = store.pool_snapshot();
        if idle == 0 || (size > 1 && idle < 2) {
            return;
        }
        let Some(_permit) = crate::flow_navigation::admit() else {
            return;
        };
        // One bounded operation per tick. The original receipt worker
        // remains independent of all projection errors and timeouts.
        let task = self.choose(now);
        let work = async {
            if task == Task::Refresh {
                self.refresh = now + PRUNE_PERIOD;
                if store.refresh_reading_periods().await? == 128 {
                    self.refresh = now + IDLE;
                }
                return Ok(true);
            }
            if task == Task::Catalog {
                let days = [1, 7, 30, 90][self.catalog_period];
                self.catalog_period = (self.catalog_period + 1) % 4;
                self.catalog = now
                    + if self.catalog_period == 0 {
                        PRUNE_PERIOD
                    } else {
                        IDLE
                    };
                store.refresh_reading_catalog(days).await?;
                return Ok(true);
            }
            if task == Task::Prune {
                self.prune = now + PRUNE_PERIOD;
                if store.prune_reading_duration().await? >= 256 {
                    self.prune = now + IDLE;
                }
                return Ok(true);
            }
            if task == Task::Finance {
                self.finance = now + PRUNE_PERIOD;
                if sales
                    .project_site_step()
                    .await
                    .map_err(|_| ExposureError::Unavailable)?
                {
                    self.finance = now + IDLE;
                }
                return Ok(true);
            }
            if task == Task::LayerFinance {
                self.layer_finance = now + PRUNE_PERIOD;
                if sales
                    .project_layer_step()
                    .await
                    .map_err(|_| ExposureError::Unavailable)?
                {
                    self.layer_finance = now + IDLE;
                }
                return Ok(true);
            }
            if task == Task::Publication {
                let ago = self.publication_ago;
                self.publication_ago = ago % 180 + 1;
                self.publication = now + if ago == 180 { PRUNE_PERIOD } else { IDLE };
                audience
                    .refresh_publication_day(ago)
                    .await
                    .map_err(|_| ExposureError::Unavailable)?;
                return Ok(true);
            }
            store.project_reading_duration(&mut self.after).await
        };
        let pause = match tokio::time::timeout(Duration::from_millis(200), work).await {
            Ok(Ok(true)) => Duration::from_millis(100),
            Ok(Ok(false)) => Duration::from_secs(5),
            _ => {
                tracing::warn!("FLOW optional analytics projection deferred");
                Duration::from_secs(10)
            }
        };
        self.next = tokio::time::Instant::now() + pause;
    }
}

async fn maintain_reading(store: &PgFlowEngine) -> Duration {
    match tokio::time::timeout(STEP_LIMIT, store.maintain_reading_sessions()).await {
        Ok(Ok((0, 0))) => PRUNE_PERIOD,
        Ok(Ok(_)) => IDLE,
        _ => {
            tracing::warn!("FLOW reading session cleanup incomplete");
            BACKOFF
        }
    }
}

async fn step(store: &PgFlowEngine, reap_due: bool) -> Result<(bool, Option<bool>), ExposureError> {
    let projected = store.project_batch().await?;
    let reaped = if reap_due {
        Some(store.reap_next(GRACE_MS).await?)
    } else {
        None
    };
    Ok((projected, reaped))
}

async fn drain(store: &PgFlowEngine) -> bool {
    tokio::time::timeout(DRAIN_LIMIT, async {
        loop {
            let attempt = async {
                if store.project_batch().await? {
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::{future::Future, task::Poll};

    #[test]
    fn maintenance_backlog_cannot_monopolize_the_worker() {
        let mut work = QualityWork::new();
        let now = work.next;
        work.after = (42, 1);
        for _ in 0..3 {
            assert_eq!(work.choose(now), Task::Refresh);
            assert_eq!(work.choose(now), Task::Catalog);
            assert_eq!(work.choose(now), Task::Prune);
            assert_eq!(work.choose(now), Task::Finance);
            assert_eq!(work.choose(now), Task::LayerFinance);
            assert_eq!(work.choose(now), Task::Publication);
            assert_eq!(work.choose(now), Task::Project);
        }
        assert_eq!(work.after, (42, 1));
        work.refresh = now + 2 * PRUNE_PERIOD;
        work.prune = work.refresh;
        work.catalog = work.refresh;
        work.finance = work.refresh;
        work.layer_finance = work.refresh;
        work.publication = work.refresh;
        assert_eq!(work.choose(now + PRUNE_PERIOD), Task::Project);
        assert_eq!(work.after, (0, 0));
    }

    #[tokio::test]
    async fn stored_notification_wakes_healthy_idle() {
        let (_send, mut stop) = oneshot::channel();
        let wake = Notify::new();
        wake.notify_one();
        let mut step = std::pin::pin!(wait_for_step(WaitState::HealthyIdle, &mut stop, &wake));
        let first = std::future::poll_fn(|cx| Poll::Ready(step.as_mut().poll(cx))).await;
        assert_eq!(first, Poll::Ready(None));
    }

    #[tokio::test]
    async fn stored_notification_does_not_skip_error_backoff() {
        let (_send, mut stop) = oneshot::channel();
        let wake = Notify::new();
        wake.notify_one();
        let started = tokio::time::Instant::now();
        let mut step = std::pin::pin!(wait_for_step(WaitState::ErrorBackoff, &mut stop, &wake));
        let first = std::future::poll_fn(|cx| Poll::Ready(step.as_mut().poll(cx))).await;
        assert_eq!(first, Poll::Pending);
        assert_eq!(step.await, None);
        assert!(started.elapsed() >= BACKOFF);
    }

    #[tokio::test]
    async fn stop_takes_precedence_over_a_stored_notification() {
        let (send, mut stop) = oneshot::channel();
        let wake = Notify::new();
        wake.notify_one();
        send.send(()).unwrap();
        assert_eq!(
            wait_for_step(WaitState::HealthyIdle, &mut stop, &wake).await,
            Some(true)
        );
    }
}
