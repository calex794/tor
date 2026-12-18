//! Bounded execution of one persisted occurrence. No timer or runtime wiring.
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
    run_verified_scheduled_tariff_tick_with_jitter(catalog, source, false).await
}

pub(super) async fn run_verified_scheduled_tariff_tick_with_jitter<S: PrivateObjectStore>(
    catalog: &PgCatalog,
    source: &PgSelectedChapterSource<S>,
    jitter: bool,
) -> ScheduledTariffTick {
    let deadline = Instant::now() + TICK_BUDGET;
    let author = PgAuthoring::new(catalog.pool());
    let claim = match timeout_at(
        deadline,
        author.claim_bound_paid_opening_slot_with_jitter(jitter),
    )
    .await
    {
        Ok(Ok(Some(claim))) => claim,
        Ok(Ok(None)) => return idle(ScheduledTariffTickStop::NoClaim),
        Ok(Err(error)) => return idle(ScheduledTariffTickStop::Failed(error)),
        Err(_) => return idle(ScheduledTariffTickStop::Deadline),
    };
    let books = PgPaidStorage::new(catalog.pool());
    let mut result = ScheduledTariffTick {
        book_id: Some(claim.book_id),
        opened: 0,
        stop: ScheduledTariffTickStop::WorkLimit,
    };
    for _ in 0..claim.max_work {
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
    result
}
