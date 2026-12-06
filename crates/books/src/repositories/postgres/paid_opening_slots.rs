//! #1467: claim a previously persisted due slot, not a new local-time plan.
//! Claiming never changes verified count, budget, publication, or access.
use super::PgAuthoring;
use crate::services::authoring::AuthorError;
use sqlx::{Postgres, Transaction};

const WORK_LIMIT: i32 = 20;
const LEASE_SECONDS: i64 = 120;
const MAX_UNIX_TIME: i64 = 253_402_300_799;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PaidOpeningSlotClaim {
    pub book_id: i64,
    pub policy_revision: i64,
    pub target_unix: i64,
    pub claim_epoch: i64,
    pub planned_chapters: i32,
    pub verified_chapters: i32,
    /// Independent per-transaction bound; does not rewrite the author count.
    pub max_work: i32,
}

impl PgAuthoring {
    /// Persist the exact occurrence selected from a locked, trusted policy.
    /// Caller holds the Book lock and has checked the live policy revision,
    /// enablement and remaining budget in this transaction. Retrying an
    /// identical plan is a no-op, even when it is already leased or closed.
    pub async fn persist_paid_opening_slot(
        tx: &mut Transaction<'_, Postgres>,
        book_id: i64,
        policy_revision: i64,
        target_unix: i64,
        planned_chapters: i32,
    ) -> Result<(), AuthorError> {
        if book_id <= 0
            || policy_revision <= 0
            || !(0..=MAX_UNIX_TIME - LEASE_SECONDS).contains(&target_unix)
            || target_unix % 60 != 0
            || planned_chapters <= 0
        {
            return Err(AuthorError::Invalid);
        }
        let inserted = sqlx::query(
            "INSERT INTO book_paid_free_opening_slots
                 (book_id,policy_revision,target_at,planned_chapters)
             VALUES ($1,$2,to_timestamp($3::bigint::double precision),$4)
             ON CONFLICT DO NOTHING",
        )
        .bind(book_id)
        .bind(policy_revision)
        .bind(target_unix)
        .bind(planned_chapters)
        .execute(&mut **tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if inserted.rows_affected() == 1 {
            return Ok(());
        }
        let existing: Option<i32> = sqlx::query_scalar(
            "SELECT planned_chapters FROM book_paid_free_opening_slots
             WHERE book_id=$1 AND policy_revision=$2
               AND target_at=to_timestamp($3::bigint::double precision)",
        )
        .bind(book_id)
        .bind(policy_revision)
        .bind(target_unix)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if existing == Some(planned_chapters) {
            Ok(())
        } else {
            Err(AuthorError::Conflict)
        }
    }

    /// Invalidate a planned or leased occurrence using the genuine database
    /// time. Caller holds the Book lock and changes the policy atomically.
    /// This does not erase existing verified openings or re-open a completed slot.
    pub async fn invalidate_paid_opening_slot(
        tx: &mut Transaction<'_, Postgres>,
        book_id: i64,
        policy_revision: i64,
        target_unix: i64,
    ) -> Result<bool, AuthorError> {
        if book_id <= 0
            || policy_revision <= 0
            || !(0..=MAX_UNIX_TIME - LEASE_SECONDS).contains(&target_unix)
            || target_unix % 60 != 0
        {
            return Err(AuthorError::Invalid);
        }
        let result = sqlx::query(
            "UPDATE book_paid_free_opening_slots SET policy_invalidated_at=clock_timestamp()
             WHERE book_id=$1 AND policy_revision=$2
               AND target_at=to_timestamp($3::bigint::double precision)
               AND closed_at IS NULL AND policy_invalidated_at IS NULL",
        )
        .bind(book_id)
        .bind(policy_revision)
        .bind(target_unix)
        .execute(&mut **tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        Ok(result.rows_affected() == 1)
    }

    /// Take the slot lock after the Book lock. A commit must also recheck
    /// live policy, chapter state, and authoritative FREE storage. This
    /// guard does not change counters or grant eligibility by itself.
    pub async fn lock_paid_opening_slot_for_commit(
        tx: &mut Transaction<'_, Postgres>,
        claim: &PaidOpeningSlotClaim,
    ) -> Result<(), AuthorError> {
        Self::lock_paid_opening_slot_inner(tx, claim, None).await
    }

    /// Deterministic contract-test seam. Runtime must use the live-clock guard.
    #[doc(hidden)]
    pub async fn lock_paid_opening_slot_for_commit_at(
        tx: &mut Transaction<'_, Postgres>,
        claim: &PaidOpeningSlotClaim,
        now_unix: i64,
    ) -> Result<(), AuthorError> {
        if !(0..=MAX_UNIX_TIME).contains(&now_unix) {
            return Err(AuthorError::Invalid);
        }
        Self::lock_paid_opening_slot_inner(tx, claim, Some(now_unix)).await
    }

    async fn lock_paid_opening_slot_inner(
        tx: &mut Transaction<'_, Postgres>,
        claim: &PaidOpeningSlotClaim,
        test_now_unix: Option<i64>,
    ) -> Result<(), AuthorError> {
        let current: Option<i32> = sqlx::query_scalar(
            "SELECT 1 FROM book_paid_free_opening_slots
             WHERE book_id=$1 AND policy_revision=$2
               AND target_at=to_timestamp($3::bigint::double precision)
               AND claim_epoch=$4 AND planned_chapters=$5 AND verified_chapters=$6
               AND closed_at IS NULL AND policy_invalidated_at IS NULL
               AND verified_chapters<planned_chapters
             FOR UPDATE",
        )
        .bind(claim.book_id)
        .bind(claim.policy_revision)
        .bind(claim.target_unix)
        .bind(claim.claim_epoch)
        .bind(claim.planned_chapters)
        .bind(claim.verified_chapters)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if current.is_none() {
            return Err(AuthorError::Conflict);
        }
        // Database wall clock sampled only after the row is locked.
        let lease_valid: bool = sqlx::query_scalar(
            "SELECT COALESCE(lease_expires_at>stamp AND target_at<=stamp,false)
             FROM book_paid_free_opening_slots,
                (SELECT COALESCE(to_timestamp($4::bigint::double precision),clock_timestamp()) AS stamp) AS lease_clock
             WHERE book_id=$1 AND policy_revision=$2
               AND target_at=to_timestamp($3::bigint::double precision)",
        )
        .bind(claim.book_id)
        .bind(claim.policy_revision)
        .bind(claim.target_unix)
        .bind(test_now_unix)
        .fetch_one(&mut **tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if lease_valid {
            Ok(())
        } else {
            Err(AuthorError::Conflict)
        }
    }

    /// Recover committed progress under the same live epoch after a successful
    /// opening or a lost response. This read never renews the lease, claims a
    /// later occurrence, or authorizes a write. Promotion compares the returned
    /// verified count again under Book -> Slot locks.
    pub async fn resume_paid_opening_claim(
        &self,
        held: &PaidOpeningSlotClaim,
    ) -> Result<Option<PaidOpeningSlotClaim>, AuthorError> {
        let verified: Option<i32> = sqlx::query_scalar(
            "SELECT verified_chapters FROM book_paid_free_opening_slots
             WHERE book_id=$1 AND policy_revision=$2
               AND target_at=to_timestamp($3::bigint::double precision)
               AND claim_epoch=$4 AND planned_chapters=$5 AND verified_chapters>=$6
               AND closed_at IS NULL AND policy_invalidated_at IS NULL
               AND verified_chapters<planned_chapters
               AND target_at<=clock_timestamp() AND lease_expires_at>clock_timestamp()",
        )
        .bind(held.book_id)
        .bind(held.policy_revision)
        .bind(held.target_unix)
        .bind(held.claim_epoch)
        .bind(held.planned_chapters)
        .bind(held.verified_chapters)
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        Ok(verified.map(|verified_chapters| PaidOpeningSlotClaim {
            verified_chapters,
            max_work: (held.planned_chapters - verified_chapters).min(WORK_LIMIT),
            ..held.clone()
        }))
    }

    /// Internal worker primitive. The caller supplies its trusted clock, not a
    /// form value. The worker must later validate this claim and policy under
    /// the Book lock before committing any verified publication or cap debit.
    pub async fn claim_paid_opening_slot_at(
        &self,
        now_unix: i64,
    ) -> Result<Option<PaidOpeningSlotClaim>, AuthorError> {
        if !(0..=MAX_UNIX_TIME - LEASE_SECONDS).contains(&now_unix) {
            return Err(AuthorError::Invalid);
        }
        let row: Option<(i64, i64, i64, i64, i32, i32)> = sqlx::query_as(
            "WITH next AS (
                 SELECT book_id,policy_revision,target_at
                 FROM book_paid_free_opening_slots
                 WHERE closed_at IS NULL AND policy_invalidated_at IS NULL
                   AND verified_chapters<planned_chapters
                   AND COALESCE(lease_expires_at,target_at)<=to_timestamp($1::bigint::double precision)
                   AND claim_epoch<9223372036854775807
                 ORDER BY COALESCE(lease_expires_at,target_at),target_at,book_id,policy_revision
                 FOR UPDATE SKIP LOCKED LIMIT 1
             )
             UPDATE book_paid_free_opening_slots AS slot
             SET claim_epoch=slot.claim_epoch+1,
                 lease_expires_at=to_timestamp(($1::bigint+$2::bigint)::double precision)
             FROM next
             WHERE slot.book_id=next.book_id AND slot.policy_revision=next.policy_revision
               AND slot.target_at=next.target_at
             RETURNING slot.book_id,slot.policy_revision,extract(epoch FROM slot.target_at)::bigint,
                       slot.claim_epoch,slot.planned_chapters,slot.verified_chapters",
        )
        .bind(now_unix)
        .bind(LEASE_SECONDS)
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        Ok(row.map(
            |(
                book_id,
                policy_revision,
                target_unix,
                claim_epoch,
                planned_chapters,
                verified_chapters,
            )| {
                PaidOpeningSlotClaim {
                    book_id,
                    policy_revision,
                    target_unix,
                    claim_epoch,
                    planned_chapters,
                    verified_chapters,
                    max_work: (planned_chapters - verified_chapters).min(WORK_LIMIT),
                }
            },
        ))
    }
}
