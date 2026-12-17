//! Bounded periodic orchestration, started only by an explicit ready runtime.
use super::{
    run_verified_scheduled_tariff_tick,
    tariff_scheduled_tick::run_verified_scheduled_tariff_tick_with_jitter, ScheduledTariffTick,
    ScheduledTariffTickStop,
};
use crate::worker_runtime::{self, Outcome, Worker};
use std::{sync::Arc, time::Duration};
use tor_books::{
    repositories::{
        postgres::{PaidOpeningPlanOutcome, PaidOpeningPlanPage, PgAuthoring},
        PgCatalog,
    },
    services::authoring::AuthorError,
};
use tor_storage::{
    repositories::paid_delivery::PgSelectedChapterSource, services::provider::PrivateObjectStore,
};

const PLAN_BUDGET: Duration = Duration::from_secs(45);
const CYCLE_PAUSE: Duration = Duration::from_secs(15);
const BUSY_PAUSE: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScheduledTariffPlanning {
    Page {
        scanned: usize,
        prepared: usize,
        skipped: usize,
        failed: usize,
    },
    Failed(AuthorError),
    Deadline,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ScheduledTariffCycle {
    pub planning: ScheduledTariffPlanning,
    pub execution: ScheduledTariffTick,
    pub next_after: i64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ScheduledTariffBatch {
    pub planning: ScheduledTariffPlanning,
    pub execution: [ScheduledTariffTick; 2],
    pub next_after: i64,
}

/// Cursor is only a scan hint. Restart from zero safely; the database owns
/// the exact occurrence, cap, authorization and committed progress.
#[derive(Default)]
pub struct ScheduledTariffWorker {
    next_after: i64,
}

impl ScheduledTariffWorker {
    /// Useful for explicit bounded sweeps and isolated integration witnesses.
    pub fn from_cursor(after: i64) -> Result<Self, AuthorError> {
        if after < 0 {
            return Err(AuthorError::Invalid);
        }
        Ok(Self { next_after: after })
    }

    fn accept_page(&mut self, page: PaidOpeningPlanPage) -> ScheduledTariffPlanning {
        self.next_after = page.next_after;
        let mut prepared = 0;
        let mut skipped = 0;
        let mut failed = 0;
        for entry in &page.entries {
            match entry.outcome {
                PaidOpeningPlanOutcome::Prepared(_) => prepared += 1,
                PaidOpeningPlanOutcome::Skipped => skipped += 1,
                PaidOpeningPlanOutcome::Failed(_) => failed += 1,
            }
        }
        ScheduledTariffPlanning::Page {
            scanned: page.entries.len(),
            prepared,
            skipped,
            failed,
        }
    }

    /// One bounded planning future and two independent durable slot claims.
    /// No detached children: dropping the parent cancels all three futures.
    pub async fn run_ready_batch<S: PrivateObjectStore>(
        &mut self,
        catalog: &PgCatalog,
        source: &PgSelectedChapterSource<S>,
    ) -> ScheduledTariffBatch {
        self.run_ready_batch_with_jitter(catalog, source, false)
            .await
    }

    async fn run_ready_batch_with_jitter<S: PrivateObjectStore>(
        &mut self,
        catalog: &PgCatalog,
        source: &PgSelectedChapterSource<S>,
        jitter: bool,
    ) -> ScheduledTariffBatch {
        let author = PgAuthoring::new(catalog.pool());
        let (planning, first, second) = tokio::join!(
            tokio::time::timeout(
                PLAN_BUDGET,
                author.plan_ready_paid_opening_page(self.next_after),
            ),
            run_verified_scheduled_tariff_tick_with_jitter(catalog, source, jitter),
            run_verified_scheduled_tariff_tick_with_jitter(catalog, source, jitter),
        );
        let planning = match planning {
            Ok(Ok(page)) => self.accept_page(page),
            Ok(Err(error)) => ScheduledTariffPlanning::Failed(error),
            Err(_) => ScheduledTariffPlanning::Deadline,
        };
        ScheduledTariffBatch {
            planning,
            execution: [first, second],
            next_after: self.next_after,
        }
    }

    /// Always drain already authorized due work even when planning failed.
    /// No implicit re-claim or parallel execution within a cycle.
    pub async fn run_cycle<S: PrivateObjectStore>(
        &mut self,
        catalog: &PgCatalog,
        source: &PgSelectedChapterSource<S>,
    ) -> ScheduledTariffCycle {
        let author = PgAuthoring::new(catalog.pool());
        let planning =
            match tokio::time::timeout(PLAN_BUDGET, author.plan_paid_opening_page(self.next_after))
                .await
            {
                Ok(Ok(page)) => self.accept_page(page),
                Ok(Err(error)) => ScheduledTariffPlanning::Failed(error),
                Err(_) => ScheduledTariffPlanning::Deadline,
            };
        let execution = run_verified_scheduled_tariff_tick(catalog, source).await;
        ScheduledTariffCycle {
            planning,
            execution,
            next_after: self.next_after,
        }
    }
}

/// Explicit start only, for a caller that has verified the full reader
/// configuration. The returned handle is intended for managed shutdown.
/// The normal server startup calls this only after its listener is ready.
pub fn start_scheduled_tariff_background<S: PrivateObjectStore + 'static>(
    catalog: PgCatalog,
    source: impl Into<Arc<PgSelectedChapterSource<S>>>,
) -> tokio::task::JoinHandle<()> {
    let source = source.into();
    worker_runtime::started(Worker::ScheduledTariff);
    let jitter = std::env::var("TOR_SCHEDULE_JITTER_ENABLED").as_deref() == Ok("1");
    tracing::info!(jitter, "DROP-U schedule jitter");
    tokio::spawn(async move {
        let mut worker = ScheduledTariffWorker::default();
        let mut pause = CYCLE_PAUSE;
        loop {
            tokio::time::sleep(pause).await;
            let cycle = worker_runtime::cycle(Worker::ScheduledTariff);
            let report = worker
                .run_ready_batch_with_jitter(&catalog, source.as_ref(), jitter)
                .await;
            let outcome = batch_outcome(&report);
            cycle.finish(outcome);
            pause = batch_pause(&report, outcome);
            if matches!(outcome, Outcome::Failure | Outcome::Timeout) {
                tracing::warn!(
                    ?report,
                    "DROP-U tariff batch incomplete; durable state retained"
                );
            } else {
                tracing::debug!(?report, "DROP-U tariff batch complete");
            }
        }
    })
}

fn cycle_outcome(report: &ScheduledTariffCycle) -> Outcome {
    if report.planning == ScheduledTariffPlanning::Deadline
        || report.execution.stop == ScheduledTariffTickStop::Deadline
    {
        return Outcome::Timeout;
    }
    if matches!(report.planning, ScheduledTariffPlanning::Failed(_))
        || matches!(report.planning, ScheduledTariffPlanning::Page { failed, .. } if failed != 0)
        || matches!(report.execution.stop, ScheduledTariffTickStop::Failed(_))
    {
        return Outcome::Failure;
    }
    if report.execution.opened > 0 || report.execution.stop == ScheduledTariffTickStop::ClosedEmpty
    {
        Outcome::Progress
    } else {
        // Prepared may be an exact replay; a business hold is not a technical failure.
        Outcome::Idle
    }
}

fn batch_outcome(report: &ScheduledTariffBatch) -> Outcome {
    let outcomes = report.execution.map(|execution| {
        cycle_outcome(&ScheduledTariffCycle {
            planning: report.planning,
            execution,
            next_after: report.next_after,
        })
    });
    for outcome in [Outcome::Timeout, Outcome::Failure, Outcome::Progress] {
        if outcomes.contains(&outcome) {
            return outcome;
        }
    }
    Outcome::Idle
}

fn batch_pause(report: &ScheduledTariffBatch, outcome: Outcome) -> Duration {
    if matches!(outcome, Outcome::Failure | Outcome::Timeout) {
        return CYCLE_PAUSE;
    }
    if report.next_after != 0 || report.execution.iter().any(|tick| tick.book_id.is_some()) {
        BUSY_PAUSE
    } else {
        CYCLE_PAUSE
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cycle_health_distinguishes_progress_and_errors_from_replay() {
        let mut report = ScheduledTariffCycle {
            planning: ScheduledTariffPlanning::Page {
                scanned: 1,
                prepared: 1,
                skipped: 0,
                failed: 0,
            },
            execution: ScheduledTariffTick {
                book_id: None,
                opened: 0,
                stop: ScheduledTariffTickStop::NoClaim,
            },
            next_after: 0,
        };
        assert_eq!(cycle_outcome(&report), Outcome::Idle);
        report.execution.opened = 1;
        assert_eq!(cycle_outcome(&report), Outcome::Progress);
        report.planning = ScheduledTariffPlanning::Failed(AuthorError::Unavailable);
        assert_eq!(cycle_outcome(&report), Outcome::Failure);
        report.execution.stop = ScheduledTariffTickStop::Deadline;
        assert_eq!(cycle_outcome(&report), Outcome::Timeout);
    }

    #[test]
    fn batch_pause_and_health_are_bounded() {
        let idle = ScheduledTariffTick {
            book_id: None,
            opened: 0,
            stop: ScheduledTariffTickStop::NoClaim,
        };
        let mut report = ScheduledTariffBatch {
            planning: ScheduledTariffPlanning::Page {
                scanned: 0,
                prepared: 0,
                skipped: 0,
                failed: 0,
            },
            execution: [idle; 2],
            next_after: 0,
        };
        assert_eq!(batch_outcome(&report), Outcome::Idle);
        assert_eq!(batch_pause(&report, Outcome::Idle), CYCLE_PAUSE);
        report.next_after = 32;
        assert_eq!(batch_pause(&report, Outcome::Idle), BUSY_PAUSE);
        report.next_after = 0;
        report.execution[0].book_id = Some(1);
        report.execution[0].opened = 1;
        assert_eq!(batch_outcome(&report), Outcome::Progress);
        assert_eq!(batch_pause(&report, Outcome::Progress), BUSY_PAUSE);
        report.execution[1].stop = ScheduledTariffTickStop::Deadline;
        assert_eq!(batch_outcome(&report), Outcome::Timeout);
        assert_eq!(batch_pause(&report, Outcome::Timeout), CYCLE_PAUSE);
    }
}
