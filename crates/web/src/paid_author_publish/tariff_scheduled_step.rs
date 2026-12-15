//! One bounded step for an already claimed occurrence. No production timer,
//! runtime wiring, claim acquisition or legacy-copy fallback.
use super::{open_verified_scheduled_illustrated_tariff, open_verified_scheduled_tariff};
use tor_books::{
    repositories::{
        paid_storage::{
            PgPaidStorage, ScheduledTariffCandidate, ScheduledTariffOpening, ScheduledTariffPlan,
        },
        postgres::PaidOpeningSlotClaim,
    },
    services::authoring::AuthorError,
};
use tor_contracts::paid_delivery::{ChapterVersionRef, PositiveId};
use tor_storage::{
    repositories::paid_delivery::PgSelectedChapterSource, services::provider::PrivateObjectStore,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ScheduledTariffStep {
    NoLiveClaim,
    ClosedEmpty,
    AlreadyOpenedOnly,
    Blocked {
        chapter_id: PositiveId,
    },
    Opened {
        receipt_id: i64,
        pinned: ChapterVersionRef,
    },
}

/// Recover the current count from PostgreSQL, not the caller's prior result.
/// A failed source stops this step; it never tries the following chapter.
pub async fn run_verified_scheduled_tariff_step<S: PrivateObjectStore>(
    books: &PgPaidStorage,
    source: &PgSelectedChapterSource<S>,
    held: &PaidOpeningSlotClaim,
) -> Result<ScheduledTariffStep, AuthorError> {
    let work = match books.plan_scheduled_tariff_step(held).await? {
        ScheduledTariffPlan::NoLiveClaim => return Ok(ScheduledTariffStep::NoLiveClaim),
        ScheduledTariffPlan::ClosedEmpty => return Ok(ScheduledTariffStep::ClosedEmpty),
        ScheduledTariffPlan::AlreadyOpenedOnly => {
            return Ok(ScheduledTariffStep::AlreadyOpenedOnly)
        }
        ScheduledTariffPlan::Blocked { chapter_id } => {
            return Ok(ScheduledTariffStep::Blocked { chapter_id });
        }
        ScheduledTariffPlan::Ready(work) => work,
    };
    let opening = ScheduledTariffOpening {
        owner: work.owner,
        claim: &work.claim,
        expected: work.candidate.body(),
    };
    let receipt_id = match &work.candidate {
        ScheduledTariffCandidate::Text(_) => {
            open_verified_scheduled_tariff(books, source, opening).await?
        }
        ScheduledTariffCandidate::Illustrated(snapshot) => {
            open_verified_scheduled_illustrated_tariff(books, source, opening, snapshot).await?
        }
    };
    Ok(ScheduledTariffStep::Opened {
        receipt_id,
        pinned: opening.expected.pinned,
    })
}
