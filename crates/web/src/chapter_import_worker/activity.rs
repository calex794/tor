//! S023: structured concurrency for one claimed import. There is no detached
//! renewer that could outlive a dropped job future or keep a dead task alive.
//! Idle time is bounded; total useful work is not bounded by chapter count.
use super::ChapterImportWorkerResult;
use std::{
    future::Future,
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};
use tokio::time::{self, Instant};
use tor_imports::{
    domain::{ChapterImportClaim, ImportJobsError, ImportLease},
    repositories::postgres::PgImportJobs,
};

const HEARTBEAT: Duration = Duration::from_secs(20);
const QUERY_TIMEOUT: Duration = Duration::from_secs(10);
const LEASE_UNAVAILABLE: Duration = Duration::from_secs(60);
const STALL_TIMEOUT: Duration = Duration::from_secs(300);

tokio::task_local! {
    static ACTIVITY: AtomicU64;
}

/// Only actual validated source, durable receipt, or transactional progress
/// counts. Outside a queued attempt (e.g. synchronous import) this is a no-op.
pub(crate) fn progress() {
    let _ = ACTIVITY.try_with(|counter| counter.fetch_add(1, Ordering::Relaxed));
}

fn generation() -> u64 {
    ACTIVITY.with(|counter| counter.load(Ordering::Relaxed))
}

type Attempt = Result<ChapterImportWorkerResult, &'static str>;

struct Watch {
    last_generation: u64,
    last_progress: Instant,
    last_contact: Instant,
}

impl Watch {
    fn new(now: Instant) -> Self {
        Self {
            last_generation: generation(),
            last_progress: now,
            last_contact: now,
        }
    }

    fn observe_progress(&mut self, now: Instant, current: u64) -> Result<(), &'static str> {
        if current != self.last_generation {
            self.last_generation = current;
            self.last_progress = now;
        }
        if now.duration_since(self.last_progress) >= STALL_TIMEOUT {
            Err("import_progress_timeout")
        } else {
            Ok(())
        }
    }

    fn response(
        &mut self,
        now: Instant,
        response: Option<Result<ImportLease, ImportJobsError>>,
    ) -> Option<Attempt> {
        use ChapterImportWorkerResult::*;
        match response {
            Some(Ok(ImportLease::Renewed | ImportLease::Busy)) => {
                // Busy may be our final transaction holding the exclusive job
                // lock. It proves DB contact, not useful progress or renewal.
                self.last_contact = now;
                None
            }
            Some(Ok(ImportLease::Succeeded)) => Some(Ok(Completed)),
            Some(Ok(ImportLease::Failed)) => Some(Ok(Failed)),
            Some(Ok(ImportLease::Retried)) => Some(Ok(Retried)),
            Some(Ok(ImportLease::Lost)) => Some(Ok(Stale)),
            _ if now.duration_since(self.last_contact) >= LEASE_UNAVAILABLE => {
                Some(Err("lease_renewal_unavailable"))
            }
            _ => None,
        }
    }
}

async fn monitor<R, F>(mut renew: R) -> Attempt
where
    R: FnMut() -> F,
    F: Future<Output = Result<ImportLease, ImportJobsError>>,
{
    let mut watch = Watch::new(Instant::now());
    loop {
        time::sleep(HEARTBEAT).await;
        watch.observe_progress(Instant::now(), generation())?;
        let response = time::timeout(QUERY_TIMEOUT, renew()).await.ok();
        if let Some(result) = watch.response(Instant::now(), response) {
            return result;
        }
    }
}

async fn run_scoped<W, R, F>(work: W, renew: R) -> Attempt
where
    W: Future<Output = Attempt>,
    R: FnMut() -> F,
    F: Future<Output = Result<ImportLease, ImportJobsError>>,
{
    ACTIVITY
        .scope(AtomicU64::new(0), async {
            tokio::select! {
                // If the writer and heartbeat observe the same terminal
                // transition, prefer the completed writer's actual result.
                biased;
                result = work => result,
                result = monitor(renew) => result,
            }
        })
        .await
}

pub(super) async fn run(
    jobs: &PgImportJobs,
    claim: &ChapterImportClaim,
    work: impl Future<Output = Attempt>,
) -> Attempt {
    run_scoped(work, || jobs.renew_lease(claim.job_id, claim.epoch)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::future::{pending, ready};

    fn watch(now: Instant) -> Watch {
        Watch {
            last_generation: 0,
            last_progress: now,
            last_contact: now,
        }
    }

    #[test]
    fn useful_progress_allows_arbitrarily_long_attempts_but_busy_does_not() {
        let start = Instant::now();
        let mut w = watch(start);
        for n in 1..=100 {
            let at = start + Duration::from_secs(n * 120);
            assert!(w.observe_progress(at, n).is_ok());
            assert!(w.response(at, Some(Ok(ImportLease::Renewed))).is_none());
        }
        let last = start + Duration::from_secs(12_000);
        assert!(w
            .response(last + STALL_TIMEOUT, Some(Ok(ImportLease::Busy)))
            .is_none());
        assert_eq!(
            w.observe_progress(last + STALL_TIMEOUT, 100),
            Err("import_progress_timeout")
        );
    }

    #[test]
    fn failed_heartbeats_do_not_hold_unavailable_work_forever() {
        let now = Instant::now();
        let mut w = watch(now);
        assert!(w.response(now + HEARTBEAT, None).is_none());
        assert_eq!(
            w.response(now + LEASE_UNAVAILABLE, Some(Err(ImportJobsError::Unavailable))),
            Some(Err("lease_renewal_unavailable"))
        );
        assert_eq!(
            w.response(now, Some(Ok(ImportLease::Lost))),
            Some(Ok(ChapterImportWorkerResult::Stale))
        );
        assert_eq!(
            w.response(now, Some(Ok(ImportLease::Succeeded))),
            Some(Ok(ChapterImportWorkerResult::Completed))
        );
    }

    #[tokio::test]
    async fn attempt_scope_is_dropped_on_completion_and_cancellation() {
        progress();
        assert_eq!(
            run_scoped(
                async {
                    assert_eq!(generation(), 0);
                    progress();
                    assert_eq!(generation(), 1);
                    Ok(ChapterImportWorkerResult::Completed)
                },
                || -> std::future::Ready<Result<ImportLease, ImportJobsError>> {
                    panic!("completed work must not renew")
                },
            )
            .await,
            Ok(ChapterImportWorkerResult::Completed)
        );
        assert!(ACTIVITY.try_with(|_| ()).is_err());
        let waiting = run_scoped(pending(), || ready(Ok(ImportLease::Renewed)));
        assert!(time::timeout(Duration::from_millis(1), waiting).await.is_err());
        assert!(ACTIVITY.try_with(|_| ()).is_err());
    }
}
