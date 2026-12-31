//! AVAIL: local readiness and completed-cycle evidence, not distributed health.
pub(crate) mod maintenance;
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};
use tor_recommendations::repositories::feedback::MaintenanceError;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Worker {
    Moderation,
    Covers,
    Import,
    Schedule,
    GuestPrefix,
    ChapterSeo,
    ScheduledTariff,
    SecurityCleanup,
    PreferenceCleanup,
    AnalyticsRetirement,
    ContextualBuild,
    Ranking,
    Achievements,
    Referral,
    SocialNotifications,
    SupportCleanup,
    ModerationBell,
    SeoAnalytics,
    MailHandoff,
    G09Schedule,
    DropPack,
    DropPlanner,
    DropActivation,
    FlowAggregate,
    FlowPublicPages,
    IndexNow,
    IndexNowSender,
}

impl Worker {
    pub(crate) const ALL: [Self; 27] = [
        Self::Moderation,
        Self::Covers,
        Self::Import,
        Self::Schedule,
        Self::GuestPrefix,
        Self::ChapterSeo,
        Self::ScheduledTariff,
        Self::SecurityCleanup,
        Self::PreferenceCleanup,
        Self::AnalyticsRetirement,
        Self::ContextualBuild,
        Self::Ranking,
        Self::Achievements,
        Self::Referral,
        Self::SocialNotifications,
        Self::SupportCleanup,
        Self::ModerationBell,
        Self::SeoAnalytics,
        Self::MailHandoff,
        Self::G09Schedule,
        Self::DropPack,
        Self::DropPlanner,
        Self::DropActivation,
        Self::FlowAggregate,
        Self::FlowPublicPages,
        Self::IndexNow,
        Self::IndexNowSender,
    ];
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Status {
    Unknown,
    StoppedByConfig,
    DependenciesMissing,
    ReadinessUnavailable,
    Ready,
    Started,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome {
    Idle,
    Progress,
    Pending,
    Retry,
    Failure,
    Timeout,
}

impl Outcome {
    // One outcome per polling round. Errors cannot be concealed by another
    // successful operation in the same round. Pending alone proves no change.
    pub fn merge(self, next: Self) -> Self {
        fn priority(outcome: Outcome) -> u8 {
            match outcome {
                Outcome::Idle => 0,
                Outcome::Pending => 1,
                Outcome::Progress => 2,
                Outcome::Retry => 3,
                Outcome::Failure => 4,
                Outcome::Timeout => 5,
            }
        }
        if priority(next) > priority(self) {
            next
        } else {
            self
        }
    }

    pub(crate) fn from_check<T, E>(
        result: Result<Result<T, E>, tokio::time::error::Elapsed>,
    ) -> Self {
        match result {
            Ok(Ok(_)) => Self::Pending,
            Ok(Err(_)) => Self::Failure,
            Err(_) => Self::Timeout,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Observation {
    pub status: Status,
    pub started: Option<Instant>,
    pub active: Option<Instant>,
    pub duration: Option<Duration>,
    pub delay: Option<Duration>,
    pub outcome: Option<Outcome>,
    pub cause: Option<MaintenanceError>,
    pub last_cycle: Option<Instant>,
    pub last_ok: Option<Instant>,
    pub last_progress: Option<Instant>,
    pub cycles: u64,
    pub progress: u64,
    pub retries: u64,
    pub failures: u64,
    pub timeouts: u64,
    pub consecutive_errors: u64,
}

impl Observation {
    pub(crate) const EMPTY: Self = Self {
        status: Status::Unknown,
        started: None,
        active: None,
        duration: None,
        delay: None,
        outcome: None,
        cause: None,
        last_cycle: None,
        last_ok: None,
        last_progress: None,
        cycles: 0,
        progress: 0,
        retries: 0,
        failures: 0,
        timeouts: 0,
        consecutive_errors: 0,
    };

    fn finish(&mut self, now: Instant, outcome: Outcome) {
        self.duration = self
            .active
            .take()
            .map(|start| now.saturating_duration_since(start));
        self.outcome = Some(outcome);
        self.cause = None;
        self.delay = None;
        self.last_cycle = Some(now);
        self.cycles = self.cycles.saturating_add(1);
        match outcome {
            Outcome::Idle | Outcome::Progress | Outcome::Pending => {
                self.last_ok = Some(now);
                self.consecutive_errors = 0;
                if outcome == Outcome::Progress {
                    self.progress = self.progress.saturating_add(1);
                    self.last_progress = Some(now);
                }
            }
            Outcome::Retry | Outcome::Failure | Outcome::Timeout => {
                let counter = match outcome {
                    Outcome::Retry => &mut self.retries,
                    Outcome::Failure => &mut self.failures,
                    _ => &mut self.timeouts,
                };
                *counter = counter.saturating_add(1);
                self.consecutive_errors = self.consecutive_errors.saturating_add(1);
            }
        }
    }
}

static OBSERVATIONS: Mutex<[Observation; Worker::ALL.len()]> =
    Mutex::new([Observation::EMPTY; Worker::ALL.len()]);

fn with(worker: Worker, update: impl FnOnce(&mut Observation)) {
    let mut data = OBSERVATIONS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    update(&mut data[worker as usize]);
}

fn startup_status(stopped: bool, requested: bool, ready: bool) -> Status {
    if stopped {
        Status::StoppedByConfig
    } else if !requested {
        Status::DependenciesMissing
    } else if !ready {
        Status::ReadinessUnavailable
    } else {
        Status::Ready
    }
}

/// Record actual startup decisions, never read settings from an HTTP request.
pub fn record_startup(worker: Worker, stopped: bool, requested: bool, ready: bool) {
    with(worker, |value| {
        value.status = startup_status(stopped, requested, ready);
    });
}

/// Startup evidence for the authenticated auxiliary consumers. The caller
/// supplies actual prepared repositories, not a second configuration read.
pub fn record_auxiliary_startup(states: [(Worker, bool); 6], bell_requested: bool) {
    for (worker, ready) in states {
        let (stopped, requested) = if worker == Worker::ModerationBell {
            (!bell_requested, bell_requested)
        } else {
            (false, ready)
        };
        record_startup(worker, stopped, requested, ready);
    }
}

pub fn record_chapter_seo_startup(requested: bool, ready: bool) {
    record_startup(Worker::ChapterSeo, !requested, requested, ready);
}

pub fn started(worker: Worker) {
    with(worker, |value| {
        *value = Observation {
            status: Status::Started,
            started: Some(Instant::now()),
            ..Observation::EMPTY
        };
    });
}

/// A cancelled or panicking cycle retains its active timestamp, not a fake
/// completion. No lock is held during any async operation.
pub struct Cycle(Worker);

pub fn cycle(worker: Worker) -> Cycle {
    with(worker, |value| value.active = Some(Instant::now()));
    Cycle(worker)
}

impl Cycle {
    fn finish_maintenance(
        self,
        outcome: Outcome,
        delay: Duration,
        cause: Option<MaintenanceError>,
    ) {
        with(self.0, |row| {
            row.finish(Instant::now(), outcome);
            row.delay = Some(delay);
            row.cause = cause;
        });
    }

    pub fn finish(self, outcome: Outcome) {
        with(self.0, |value| value.finish(Instant::now(), outcome));
    }
}

pub(crate) fn snapshot() -> [Observation; Worker::ALL.len()] {
    *OBSERVATIONS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn multi_operation_round_keeps_the_most_conservative_outcome() {
        let outcomes = [
            Outcome::Idle,
            Outcome::Pending,
            Outcome::Progress,
            Outcome::Retry,
            Outcome::Failure,
            Outcome::Timeout,
        ];
        for (i, left) in outcomes.iter().copied().enumerate() {
            for (j, right) in outcomes.iter().copied().enumerate() {
                assert_eq!(left.merge(right), outcomes[i.max(j)]);
            }
        }
        let successful = Outcome::from_check::<(), ()>(Ok(Ok(())));
        let failed = Outcome::from_check::<(), ()>(Ok(Err(())));
        assert_eq!(successful, Outcome::Pending);
        assert_eq!(failed, Outcome::Failure);
    }

    #[test]
    fn registry_is_dense_and_unique() {
        for (index, worker) in Worker::ALL.iter().enumerate() {
            assert_eq!(*worker as usize, index);
        }
    }

    #[test]
    fn startup_does_not_invent_running_worker() {
        assert_eq!(startup_status(true, true, true), Status::StoppedByConfig);
        assert_eq!(
            startup_status(false, false, false),
            Status::DependenciesMissing
        );
        assert_eq!(
            startup_status(false, true, false),
            Status::ReadinessUnavailable
        );
        assert_eq!(startup_status(false, true, true), Status::Ready);
    }

    #[test]
    fn errors_and_idle_are_distinct_from_progress() {
        let mut row = Observation::EMPTY;
        let now = Instant::now();
        row.active = Some(now);
        assert!(row.last_ok.is_none());
        row.finish(now, Outcome::Retry);
        row.finish(now, Outcome::Failure);
        row.finish(now, Outcome::Timeout);
        assert_eq!(row.cycles, 3);
        assert_eq!(row.consecutive_errors, 3);
        assert!(row.last_ok.is_none());
        assert_eq!((row.retries, row.failures, row.timeouts), (1, 1, 1));
        row.finish(now, Outcome::Pending);
        assert_eq!(row.retries, 1);
        assert_eq!(row.consecutive_errors, 0);
        assert_eq!(row.progress, 0);
        assert_eq!(row.outcome, Some(Outcome::Pending));
        row.finish(now, Outcome::Idle);
        assert_eq!(row.progress, 0);
        assert!(row.last_progress.is_none());
        assert_eq!(row.last_ok, Some(now));
        assert_eq!(row.consecutive_errors, 0);
        row.finish(now, Outcome::Progress);
        assert_eq!(row.progress, 1);
        assert_eq!(row.last_progress, Some(now));
        assert!(row.active.is_none());
    }
}
