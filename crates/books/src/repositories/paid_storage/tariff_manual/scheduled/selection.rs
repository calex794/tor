//! Deterministic next paid chapter under Book -> authorization -> Slot -> Cap.
//! No provider traffic, new version, debit or timer in this planning step.
use super::*;
use tor_contracts::paid_delivery::{ChapterVersionRef, PositiveId};

#[derive(Debug)]
pub enum ScheduledTariffCandidate {
    Text(TariffCandidate),
    Illustrated(IllustratedTariffCandidate),
}

impl ScheduledTariffCandidate {
    pub fn body(&self) -> &TariffCandidate {
        match self {
            Self::Text(body) => body,
            Self::Illustrated(snapshot) => &snapshot.body,
        }
    }
}

#[derive(Debug)]
pub struct ScheduledTariffWork {
    pub owner: i64,
    pub claim: PaidOpeningSlotClaim,
    pub candidate: ScheduledTariffCandidate,
}

#[derive(Debug)]
pub enum ScheduledTariffPlan {
    NoLiveClaim,
    ClosedEmpty,
    /// The remaining PAID chapters were already opened in this occurrence.
    AlreadyOpenedOnly,
    Blocked {
        chapter_id: PositiveId,
    },
    Ready(Box<ScheduledTariffWork>),
}

impl PgPaidStorage {
    /// Recover the live verified count, choose the next exact current edition
    /// and release the fences. The actual writer repeats order and identity
    /// checks before and after the provider read. A new lease is never claimed
    /// implicitly here.
    pub async fn plan_scheduled_tariff_step(
        &self,
        held: &PaidOpeningSlotClaim,
    ) -> Result<ScheduledTariffPlan, AuthorError> {
        let Some(claim) = PgAuthoring::new(self.pool.clone())
            .resume_paid_opening_claim(held)
            .await?
        else {
            return Ok(ScheduledTariffPlan::NoLiveClaim);
        };
        let mut tx = self.pool.begin().await.map_err(map_write)?;
        let owner = lock_bound_book(&mut tx, &claim).await?;
        lock_bound_slot(&mut tx, &claim).await?;
        let plan = plan_locked(&mut tx, owner, claim).await?;
        tx.commit().await.map_err(map_write)?;
        Ok(plan)
    }
}

async fn lock_bound_book(
    tx: &mut Transaction<'_, Postgres>,
    claim: &PaidOpeningSlotClaim,
) -> Result<i64, AuthorError> {
    sqlx::query_scalar(
        "SELECT b.owner_user_id FROM books b
         JOIN book_paid_opening_authorizations a ON a.book_id=b.id
           AND a.owner_user_id=b.owner_user_id AND a.id=$2
         JOIN users u ON u.id=b.owner_user_id AND u.account_state='active'
         WHERE b.id=$1 AND b.visibility='public' AND b.visibility_status='active'
           AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
           AND NOT b.admin_hold AND NOT b.is_deleted FOR UPDATE OF b",
    )
    .bind(claim.book_id)
    .bind(claim.policy_revision)
    .fetch_optional(&mut **tx)
    .await
    .map_err(map_write)?
    .ok_or(AuthorError::Conflict)
}

async fn next_unopened(
    tx: &mut Transaction<'_, Postgres>,
    claim: &PaidOpeningSlotClaim,
) -> Result<Option<(i64, Option<i64>)>, AuthorError> {
    // Do not filter away held, draft, hidden or unsupported paid editions:
    // an unusable first chapter blocks instead of skipping ahead. Exclude
    // this occurrence's committed receipts even if an author reclosed them.
    sqlx::query_as(
        "SELECT c.id,p.version_id FROM chapters c
         LEFT JOIN chapter_publications p ON p.chapter_id=c.id
         WHERE c.book_id=$1 AND c.access_level='paid'
           AND NOT EXISTS (
             SELECT 1 FROM chapter_tariff_transition_receipts r
             WHERE r.book_id=$1 AND r.authorization_id=$2
               AND r.target_at=to_timestamp($3::bigint::double precision)
               AND r.chapter_id=c.id)
         ORDER BY c.chapter_no,c.id LIMIT 1",
    )
    .bind(claim.book_id)
    .bind(claim.policy_revision)
    .bind(claim.target_unix)
    .fetch_optional(&mut **tx)
    .await
    .map_err(map_write)
}

pub(super) async fn require_next(
    tx: &mut Transaction<'_, Postgres>,
    opening: ScheduledTariffOpening<'_>,
) -> Result<(), AuthorError> {
    let pinned = opening.expected.pinned;
    if next_unopened(tx, opening.claim).await?
        != Some((pinned.chapter_id.get(), Some(pinned.version_id.get())))
    {
        return Err(AuthorError::Conflict);
    }
    Ok(())
}

async fn plan_locked(
    tx: &mut Transaction<'_, Postgres>,
    owner: i64,
    claim: PaidOpeningSlotClaim,
) -> Result<ScheduledTariffPlan, AuthorError> {
    let Some((chapter, version)) = next_unopened(tx, &claim).await? else {
        return if PgAuthoring::close_bound_paid_opening_if_no_paid_chapters(tx, &claim).await? {
            Ok(ScheduledTariffPlan::ClosedEmpty)
        } else {
            Ok(ScheduledTariffPlan::AlreadyOpenedOnly)
        };
    };
    let chapter_id = PositiveId::new(chapter).map_err(|_| AuthorError::Unavailable)?;
    let blocked = ScheduledTariffPlan::Blocked { chapter_id };
    let Some(version) = version else {
        return Ok(blocked);
    };
    let pinned = ChapterVersionRef {
        chapter_id,
        version_id: PositiveId::new(version).map_err(|_| AuthorError::Unavailable)?,
    };
    let candidate = if let Some(text) =
        inspect_tariff_candidate(&mut **tx, owner, claim.book_id, pinned).await?
    {
        ScheduledTariffCandidate::Text(text)
    } else {
        match inspect_illustrated(tx, owner, claim.book_id, pinned).await {
            Ok(Some(snapshot)) => ScheduledTariffCandidate::Illustrated(snapshot),
            Ok(None) | Err(AuthorError::Conflict) => return Ok(blocked),
            Err(error) => return Err(error),
        }
    };
    if candidate.body().price_amount <= 0 {
        return Ok(blocked);
    }
    Ok(ScheduledTariffPlan::Ready(Box::new(ScheduledTariffWork {
        owner,
        claim,
        candidate,
    })))
}
