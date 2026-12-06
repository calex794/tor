//! #1467: claim a previously persisted due slot, not a new local-time plan.
//! Claiming never changes verified count, budget, publication, or access.
use super::PgAuthoring;
use crate::services::authoring::AuthorError;

const WORK_LIMIT: i32 = 20;
const LEASE_SECONDS: i64 = 120;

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
    /// Internal worker primitive. The caller supplies its trusted clock, not a
    /// form value. The worker must later validate this claim and policy under
    /// the Book lock before committing any verified publication or cap debit.
    pub async fn claim_paid_opening_slot_at(
        &self,
        now_unix: i64,
    ) -> Result<Option<PaidOpeningSlotClaim>, AuthorError> {
        if !(0..=253_402_300_799 - LEASE_SECONDS).contains(&now_unix) {
            return Err(AuthorError::Invalid);
        }
        let row: Option<(i64, i64, i64, i64, i32, i32)> = sqlx::query_as(
            "WITH next AS (
                 SELECT book_id,policy_revision,target_at
                 FROM book_paid_free_opening_slots
                 WHERE closed_at IS NULL AND verified_chapters<planned_chapters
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
