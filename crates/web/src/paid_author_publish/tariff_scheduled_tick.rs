//! Bounded execution of persisted occurrences, with shared batch budgets.
use super::{run_verified_scheduled_tariff_step, ScheduledTariffStep};
use std::time::Duration;
use tokio::time::{timeout_at, Instant};
use tor_books::{
    repositories::{paid_storage::PgPaidStorage, postgres::PgAuthoring, PgCatalog},
    services::authoring::AuthorError,
};
use tor_contracts::paid_delivery::PositiveId;
use tor_storage::{
    repositories::paid_delivery::PgSelectedChapterSource, services::provider::PrivateObjectStore,
};

// Includes claim acquisition and all proof/commit work, not 90s per chapter.
const TICK_BUDGET: Duration = Duration::from_secs(90);
const MAX_BATCH_CLAIMS: usize = 4;
const MAX_BATCH_STEPS: i32 = 20;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScheduledTariffTickStop {
    NoClaim,
    NoLiveClaim,
    ClosedEmpty,
    AlreadyOpenedOnly,
    Blocked(PositiveId),
    WorkLimit,
    Deadline,
    Failed(AuthorError),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ScheduledTariffTick {
    pub book_id: Option<i64>,
    /// Observed successful steps, not an authoritative debit ledger.
    pub opened: i32,
    pub stop: ScheduledTariffTickStop,
}

/// Bounded diagnostic report, not a financial or durable progress ledger.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ScheduledTariffBatch {
    pub ticks: Vec<ScheduledTariffTick>,
    /// Includes unsuccessful or cancelled step attempts.
    pub attempted: i32,
}

impl ScheduledTariffBatch {
    pub fn opened(&self) -> i32 {
        self.ticks.iter().map(|tick| tick.opened).sum()
    }
}

fn idle(stop: ScheduledTariffTickStop) -> ScheduledTariffTick {
    ScheduledTariffTick {
        book_id: None,
        opened: 0,
        stop,
    }
}

/// Claim once and drain only the initial lease's bounded work allowance.
/// A timed-out commit may have succeeded. Never retry by guessing counters.
pub async fn run_verified_scheduled_tariff_tick<S: PrivateObjectStore>(
    catalog: &PgCatalog,
    source: &PgSelectedChapterSource<S>,
) -> ScheduledTariffTick {
    run_tick(
        catalog,
        source,
        Instant::now() + TICK_BUDGET,
        MAX_BATCH_STEPS,
    )
    .await
    .0
}

/// Claim and drain at most four occurrences serially, never resetting the
/// 90-second deadline or 20-step budget. Business holds do not block other
/// eligible occurrences; technical failures and timeouts stop the batch.
pub async fn run_verified_scheduled_tariff_batch<S: PrivateObjectStore>(
    catalog: &PgCatalog,
    source: &PgSelectedChapterSource<S>,
) -> ScheduledTariffBatch {
    let deadline = Instant::now() + TICK_BUDGET;
    let mut batch = ScheduledTariffBatch {
        ticks: Vec::with_capacity(MAX_BATCH_CLAIMS),
        attempted: 0,
    };
    for _ in 0..MAX_BATCH_CLAIMS {
        let remaining = MAX_BATCH_STEPS - batch.attempted;
        if remaining == 0 {
            break;
        }
        let (tick, attempted) = run_tick(catalog, source, deadline, remaining).await;
        batch.attempted += attempted;
        let terminal = matches!(
            tick.stop,
            ScheduledTariffTickStop::NoClaim
                | ScheduledTariffTickStop::Deadline
                | ScheduledTariffTickStop::Failed(_)
        );
        batch.ticks.push(tick);
        if terminal {
            break;
        }
    }
    batch
}

async fn run_tick<S: PrivateObjectStore>(
    catalog: &PgCatalog,
    source: &PgSelectedChapterSource<S>,
    deadline: Instant,
    remaining: i32,
) -> (ScheduledTariffTick, i32) {
    if Instant::now() >= deadline {
        return (idle(ScheduledTariffTickStop::Deadline), 0);
    }
    let author = PgAuthoring::new(catalog.pool());
    let claim = match timeout_at(deadline, author.claim_bound_paid_opening_slot()).await {
        Ok(Ok(Some(claim))) => claim,
        Ok(Ok(None)) => return (idle(ScheduledTariffTickStop::NoClaim), 0),
        Ok(Err(error)) => return (idle(ScheduledTariffTickStop::Failed(error)), 0),
        Err(_) => return (idle(ScheduledTariffTickStop::Deadline), 0),
    };
    let books = PgPaidStorage::new(catalog.pool());
    let mut result = ScheduledTariffTick {
        book_id: Some(claim.book_id),
        opened: 0,
        stop: ScheduledTariffTickStop::WorkLimit,
    };
    let mut attempted = 0;
    for _ in 0..claim.max_work.min(remaining) {
        if Instant::now() >= deadline {
            result.stop = ScheduledTariffTickStop::Deadline;
            break;
        }
        attempted += 1;
        result.stop = match timeout_at(
            deadline,
            run_verified_scheduled_tariff_step(&books, source, &claim),
        )
        .await
        {
            Ok(Ok(ScheduledTariffStep::Opened { .. })) => {
                result.opened += 1;
                continue;
            }
            Ok(Ok(ScheduledTariffStep::NoLiveClaim)) => ScheduledTariffTickStop::NoLiveClaim,
            Ok(Ok(ScheduledTariffStep::ClosedEmpty)) => ScheduledTariffTickStop::ClosedEmpty,
            Ok(Ok(ScheduledTariffStep::AlreadyOpenedOnly)) => {
                ScheduledTariffTickStop::AlreadyOpenedOnly
            }
            Ok(Ok(ScheduledTariffStep::Blocked { chapter_id })) => {
                ScheduledTariffTickStop::Blocked(chapter_id)
            }
            Ok(Err(error)) => ScheduledTariffTickStop::Failed(error),
            Err(_) => ScheduledTariffTickStop::Deadline,
        };
        break;
    }
    (result, attempted)
}
