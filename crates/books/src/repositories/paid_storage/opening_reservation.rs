//! #1467: reserve an exact FREE edition identity, not a readable chapter.
//! No S3 calls, plaintext, grant, cap debit, or publication in this stage.
use super::PgPaidStorage;
use crate::{
    repositories::postgres::{PaidOpeningSlotClaim, PgAuthoring},
    services::authoring::AuthorError,
};
use sqlx::{Postgres, Transaction};
use tor_contracts::paid_delivery::{ChapterVersionRef, PositiveId};

impl PgPaidStorage {
    /// Caller must first resolve and validate the live owner policy. Keep the
    /// lock order Book, then Slot; bind the reservation to the exact paid head.
    /// A valid replacement lease may use the same immutable preparation, but
    /// an obsolete, expired, or cancelled slot cannot prepare anything.
    pub async fn reserve_paid_opening_free_version(
        tx: &mut Transaction<'_, Postgres>,
        claim: &PaidOpeningSlotClaim,
        current: ChapterVersionRef,
    ) -> Result<PositiveId, AuthorError> {
        Self::check_paid_opening_archive_provenance(tx, claim.book_id, current).await?;
        PgAuthoring::lock_paid_opening_slot_for_commit(tx, claim).await?;
        let existing: Option<(i64, i64)> = sqlx::query_as(
            "SELECT expected_paid_version_id,reserved_free_version_id
             FROM book_paid_opening_preparations
             WHERE book_id=$1 AND policy_revision=$2
               AND target_at=to_timestamp($3::bigint::double precision)
               AND chapter_id=$4",
        )
        .bind(claim.book_id)
        .bind(claim.policy_revision)
        .bind(claim.target_unix)
        .bind(current.chapter_id.get())
        .fetch_optional(&mut **tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if let Some((expected, reserved)) = existing {
            if expected != current.version_id.get() {
                return Err(AuthorError::Conflict);
            }
            return PositiveId::new(reserved).map_err(|_| AuthorError::Unavailable);
        }
        // Reservation is not a debit, but it may not create more future
        // identities than the immutable slot plan allows.
        let prepared: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM book_paid_opening_preparations
             WHERE book_id=$1 AND policy_revision=$2
               AND target_at=to_timestamp($3::bigint::double precision)",
        )
        .bind(claim.book_id)
        .bind(claim.policy_revision)
        .bind(claim.target_unix)
        .fetch_one(&mut **tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if prepared >= i64::from(claim.planned_chapters) {
            return Err(AuthorError::Conflict);
        }
        let reserved: i64 = sqlx::query_scalar(
            "INSERT INTO book_paid_opening_preparations
                (book_id,policy_revision,target_at,chapter_id,
                 expected_paid_version_id,reserved_free_version_id)
             VALUES ($1,$2,to_timestamp($3::bigint::double precision),$4,$5,
                     nextval(pg_get_serial_sequence('chapter_versions','id')))
             RETURNING reserved_free_version_id",
        )
        .bind(claim.book_id)
        .bind(claim.policy_revision)
        .bind(claim.target_unix)
        .bind(current.chapter_id.get())
        .bind(current.version_id.get())
        .fetch_one(&mut **tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        PositiveId::new(reserved).map_err(|_| AuthorError::Unavailable)
    }
}
