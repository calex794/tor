//! Independent, bounded loops sharing the application pool and AVAIL counters.
use super::{cycle, record_startup, started, Outcome, Worker};
use std::{future::Future, time::Duration};
use tor_accounts::repositories::PgAccounts;
use tor_recommendations::repositories::feedback::MaintenanceError;

#[derive(Clone, Copy)]
pub(crate) struct Schedule {
    worker: Worker,
    deadline: Duration,
    progress: Duration,
    max_idle: Duration,
    unavailable: &'static str,
}

pub(crate) const SECURITY: Schedule = Schedule {
    worker: Worker::SecurityCleanup,
    deadline: Duration::from_secs(15),
    progress: Duration::from_secs(30),
    max_idle: Duration::from_secs(300),
    unavailable: "TOR_ACCOUNT_RETENTION_UNAVAILABLE",
};

pub(crate) const PREFERENCES: Schedule = Schedule {
    worker: Worker::PreferenceCleanup,
    deadline: Duration::from_millis(1500),
    progress: Duration::from_secs(2),
    max_idle: Duration::from_secs(60),
    unavailable: "TOR_RECOMMENDATION_PREFERENCES_RETENTION_UNAVAILABLE",
};

pub(crate) const RETIREMENT: Schedule = Schedule {
    worker: Worker::AnalyticsRetirement,
    deadline: Duration::from_secs(1),
    progress: Duration::from_secs(1),
    max_idle: Duration::from_secs(300),
    unavailable: "TOR_ANALYTICS_RETIREMENT_UNAVAILABLE",
};

pub(crate) const CONTEXTUAL: Schedule = Schedule {
    worker: Worker::ContextualBuild,
    deadline: Duration::from_secs(2),
    progress: Duration::from_millis(250),
    // A refresh can arrive immediately after the idle query took its snapshot.
    max_idle: Duration::from_secs(10),
    unavailable: "TOR_CONTEXTUAL_BUILD_UNAVAILABLE",
};

#[derive(Default)]
struct Pace {
    idle: u32,
    errors: u32,
}

impl Pace {
    fn next(&mut self, job: Schedule, outcome: Outcome, spare: bool) -> Duration {
        let delay = match outcome {
            Outcome::Idle => {
                self.errors = 0;
                let initial: u64 = if job.worker == Worker::SecurityCleanup {
                    60
                } else {
                    5
                };
                let wait = Duration::from_secs(initial << self.idle);
                self.idle = (self.idle + 1).min(6);
                wait.min(job.max_idle)
            }
            Outcome::Failure | Outcome::Timeout | Outcome::Retry => {
                self.idle = 0;
                let wait = Duration::from_secs(5_u64 << self.errors);
                self.errors = (self.errors + 1).min(4);
                wait.min(Duration::from_secs(60))
            }
            Outcome::Pending | Outcome::Progress => {
                *self = Self::default();
                if outcome == Outcome::Pending {
                    Duration::from_secs(5)
                } else {
                    job.progress
                }
            }
        };
        // Always allow another bounded attempt, even under sustained pressure.
        if spare {
            delay
        } else {
            delay.max(Duration::from_secs(5))
        }
    }
}

fn spare_capacity(accounts: &PgAccounts) -> bool {
    let pool = accounts.pool();
    let busy = (pool.size() as usize).saturating_sub(pool.num_idle());
    !pool.is_closed() && busy.saturating_add(1) < pool.options().get_max_connections() as usize
}

pub(crate) fn changed(rows: u64) -> Outcome {
    if rows == 0 {
        Outcome::Idle
    } else {
        Outcome::Progress
    }
}

impl Schedule {
    pub(crate) fn missing(self) {
        record_startup(self.worker, false, false, false);
    }

    pub(crate) async fn run<F, Fut>(self, accounts: &PgAccounts, mut operation: F)
    where
        F: FnMut() -> Fut,
        Fut: Future<Output = Result<Outcome, MaintenanceError>>,
    {
        started(self.worker);
        let mut pace = Pace::default();
        let mut previous = None;
        loop {
            let observation = cycle(self.worker);
            let spare = spare_capacity(accounts);
            let (outcome, reason) = match tokio::time::timeout(self.deadline, operation()).await {
                Ok(Ok(outcome)) => (outcome, None),
                Ok(Err(reason)) => {
                    let outcome = match reason {
                        MaintenanceError::PoolTimeout | MaintenanceError::LockTimeout => {
                            Outcome::Timeout
                        }
                        _ => Outcome::Failure,
                    };
                    (outcome, Some(reason))
                }
                Err(_) => (Outcome::Timeout, None),
            };
            let delay = pace.next(self, outcome, spare && spare_capacity(accounts));
            observation.finish_maintenance(outcome, delay, reason);
            if matches!(outcome, Outcome::Failure | Outcome::Timeout) {
                eprintln!("{} outcome={outcome:?} cause={reason:?}", self.unavailable);
            } else if self.worker == Worker::AnalyticsRetirement && previous != Some(outcome) {
                if outcome == Outcome::Idle {
                    eprintln!("TOR_ANALYTICS_DATABASE_RETIREMENT_IDLE");
                } else {
                    eprintln!("TOR_ANALYTICS_RETIREMENT_PENDING");
                }
            }
            previous = Some(outcome);
            tokio::time::sleep(delay).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contextual_refresh_after_long_idle_fits_the_cursor_watchdog() {
        for spare in [true, false] {
            let mut pace = Pace::default();
            for attempt in 0..100 {
                let delay = pace.next(CONTEXTUAL, Outcome::Idle, spare);
                let seconds = if attempt == 0 { 5 } else { 10 };
                assert_eq!(delay, Duration::from_secs(seconds));
                // Allow both the in-flight empty query and the first page their full deadlines.
                let worst = CONTEXTUAL.deadline + delay + CONTEXTUAL.deadline;
                assert!(worst < Duration::from_secs(20));
            }
        }
    }

    #[test]
    fn idle_and_failures_back_off_independently_and_recover() {
        for job in [SECURITY, PREFERENCES, RETIREMENT, CONTEXTUAL] {
            let mut pace = Pace::default();
            for _ in 0..100 {
                assert!(pace.next(job, Outcome::Idle, true) <= job.max_idle);
            }
            assert_eq!(pace.next(job, Outcome::Idle, true), job.max_idle);
            for seconds in [5, 10, 20, 40, 60, 60] {
                assert_eq!(
                    pace.next(job, Outcome::Failure, true),
                    Duration::from_secs(seconds)
                );
            }
            assert_eq!(pace.next(job, Outcome::Progress, true), job.progress);
            assert_eq!(
                pace.next(job, Outcome::Timeout, true),
                Duration::from_secs(5)
            );
        }
    }

    #[test]
    fn pool_pressure_and_pending_work_never_accelerate_or_starve() {
        let mut pace = Pace::default();
        let normal = Duration::from_secs(5);
        for job in [PREFERENCES, RETIREMENT, CONTEXTUAL] {
            assert_eq!(pace.next(job, Outcome::Progress, false), normal);
            assert_eq!(pace.next(job, Outcome::Progress, true), job.progress);
        }
        for _ in 0..100 {
            assert_eq!(pace.next(RETIREMENT, Outcome::Pending, true), normal);
        }
        assert_eq!(pace.next(RETIREMENT, Outcome::Idle, true), normal);
    }
}
