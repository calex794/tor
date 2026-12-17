//! Bounded periodic orchestration, started only by an explicit ready runtime.
use super::{
    run_verified_scheduled_tariff_batch, ScheduledTariffBatch, ScheduledTariffTickStop,
};
use crate::worker_runtime::{self, Outcome, Worker};
use std::{sync::Arc, time::Duration};
use tor_books::{
    repositories::{
        postgres::{PaidOpeningPlanOutcome, PgAuthoring},
        PgCatalog,
    },
    services::authoring::AuthorError,
};
use tor_storage::{
    repositories::paid_delivery::PgSelectedChapterSource, services::provider::PrivateObjectStore,
};

const PLAN_BUDGET: Duration = Duration::from_secs(45);
const PLAN_MAX_PAGES: usize = 8;
const CYCLE_PAUSE: Duration = Duration::from_secs(15);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScheduledTariffPlanning {
    /// Aggregate of completed pages in a bounded planning burst.
    Page {
        scanned: usize,
        prepared: usize,
        skipped: usize,
        failed: usize,
    },
    Failed(AuthorError),
    Deadline,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ScheduledTariffCycle {
    pub planning: ScheduledTariffPlanning,
    pub execution: ScheduledTariffBatch,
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

    async fn plan_burst(&mut self, author: &PgAuthoring) -> ScheduledTariffPlanning {
        // One total deadline, not another 45 seconds for each page. Advance
        // only after a completed page; interrupted durable plans can replay.
        let deadline = tokio::time::Instant::now() + PLAN_BUDGET;
        let (mut scanned, mut prepared, mut skipped, mut failed) = (0, 0, 0, 0);
        for _ in 0..PLAN_MAX_PAGES {
            let page = match tokio::time::timeout_at(
                deadline,
                author.plan_paid_opening_page(self.next_after),
            )
            .await
            {
                Ok(Ok(page)) => page,
                Ok(Err(error)) => return ScheduledTariffPlanning::Failed(error),
                Err(_) => return ScheduledTariffPlanning::Deadline,
            };
            self.next_after = page.next_after;
            scanned += page.entries.len();
            for entry in page.entries {
                match entry.outcome {
                    PaidOpeningPlanOutcome::Prepared(_) => prepared += 1,
                    PaidOpeningPlanOutcome::Skipped => skipped += 1,
                    PaidOpeningPlanOutcome::Failed(_) => failed += 1,
                }
            }
            // Never wrap and plan the same book twice within one burst.
            if self.next_after == 0 {
                break;
            }
        }
        ScheduledTariffPlanning::Page {
            scanned,
            prepared,
            skipped,
            failed,
        }
    }

    /// Always drain already authorized due work even when planning failed.
    /// One shared bounded serial execution batch; no parallel provider work.
    pub async fn run_cycle<S: PrivateObjectStore>(
        &mut self,
        catalog: &PgCatalog,
        source: &PgSelectedChapterSource<S>,
    ) -> ScheduledTariffCycle {
        let author = PgAuthoring::new(catalog.pool());
        let planning = self.plan_burst(&author).await;
        let execution = run_verified_scheduled_tariff_batch(catalog, source).await;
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
    tokio::spawn(async move {
        let mut worker = ScheduledTariffWorker::default();
        loop {
            // Fixed delay, not a backlog of interval ticks.
            tokio::time::sleep(CYCLE_PAUSE).await;
            let cycle = worker_runtime::cycle(Worker::ScheduledTariff);
            let report = worker.run_cycle(&catalog, source.as_ref()).await;
            cycle.finish(cycle_outcome(&report));
            log_cycle(&report);
        }
    })
}

fn cycle_outcome(report: &ScheduledTariffCycle) -> Outcome {
    if report.planning == ScheduledTariffPlanning::Deadline
        || report
            .execution
            .ticks
            .iter()
            .any(|tick| tick.stop == ScheduledTariffTickStop::Deadline)
    {
        return Outcome::Timeout;
    }
    if matches!(report.planning, ScheduledTariffPlanning::Failed(_))
        || matches!(report.planning, ScheduledTariffPlanning::Page { failed, .. } if failed != 0)
        || report
            .execution
            .ticks
            .iter()
            .any(|tick| matches!(tick.stop, ScheduledTariffTickStop::Failed(_)))
    {
        return Outcome::Failure;
    }
    if report.execution.opened() > 0
        || report
            .execution
            .ticks
            .iter()
            .any(|tick| tick.stop == ScheduledTariffTickStop::ClosedEmpty)
    {
        Outcome::Progress
    } else {
        // Prepared may be an exact replay; a business hold is not a technical failure.
        Outcome::Idle
    }
}

fn log_cycle(report: &ScheduledTariffCycle) {
    let planning_error = match report.planning {
        ScheduledTariffPlanning::Page { failed, .. } => failed != 0,
        _ => true,
    };
    if planning_error
        || report.execution.ticks.iter().any(|tick| {
            matches!(
                tick.stop,
                ScheduledTariffTickStop::Failed(_) | ScheduledTariffTickStop::Deadline
            )
        })
    {
        tracing::warn!(
            ?report,
            "DROP-U tariff cycle incomplete; durable state retained"
        );
    } else {
        tracing::debug!(?report, "DROP-U tariff cycle complete");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paid_author_publish::ScheduledTariffTick;

    #[test]
    fn cycle_health_distinguishes_progress_and_errors_from_replay() {
        let mut report = ScheduledTariffCycle {
            planning: ScheduledTariffPlanning::Page {
                scanned: 1,
                prepared: 1,
                skipped: 0,
                failed: 0,
            },
            execution: ScheduledTariffBatch {
                ticks: vec![ScheduledTariffTick {
                    book_id: None,
                    opened: 0,
                    stop: ScheduledTariffTickStop::NoClaim,
                }],
                attempted: 0,
            },
            next_after: 0,
        };
        assert_eq!(cycle_outcome(&report), Outcome::Idle);
        report.execution.ticks[0].opened = 1;
        assert_eq!(cycle_outcome(&report), Outcome::Progress);
        report.execution.ticks.push(ScheduledTariffTick {
            book_id: Some(2),
            opened: 0,
            stop: ScheduledTariffTickStop::Failed(AuthorError::Unavailable),
        });
        assert_eq!(cycle_outcome(&report), Outcome::Failure);
        report.planning = ScheduledTariffPlanning::Failed(AuthorError::Unavailable);
        assert_eq!(cycle_outcome(&report), Outcome::Failure);
        report.execution.ticks[1].stop = ScheduledTariffTickStop::Deadline;
        assert_eq!(cycle_outcome(&report), Outcome::Timeout);
    }
}
