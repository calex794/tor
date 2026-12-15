//! Callable periodic orchestration; deliberately not registered at startup.
use super::{run_verified_scheduled_tariff_tick, ScheduledTariffTick, ScheduledTariffTickStop};
use std::time::Duration;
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
/// Nothing in the normal server startup invokes this yet.
pub fn start_scheduled_tariff_background<S: PrivateObjectStore + 'static>(
    catalog: PgCatalog,
    source: PgSelectedChapterSource<S>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut worker = ScheduledTariffWorker::default();
        loop {
            // Fixed delay, not a backlog of interval ticks.
            tokio::time::sleep(CYCLE_PAUSE).await;
            let report = worker.run_cycle(&catalog, &source).await;
            log_cycle(&report);
        }
    })
}

fn log_cycle(report: &ScheduledTariffCycle) {
    let planning_error = match report.planning {
        ScheduledTariffPlanning::Page { failed, .. } => failed != 0,
        _ => true,
    };
    if planning_error
        || matches!(
            report.execution.stop,
            ScheduledTariffTickStop::Failed(_) | ScheduledTariffTickStop::Deadline
        )
    {
        tracing::warn!(
            ?report,
            "DROP-U tariff cycle incomplete; durable state retained"
        );
    } else {
        tracing::debug!(?report, "DROP-U tariff cycle complete");
    }
}
