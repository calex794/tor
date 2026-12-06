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
        Self::check_paid_opening_no_working_draft(tx, current.chapter_id).await?;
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

    /// Called only with the Book lock. Protect a private working version even
    /// if the public PAID pointer has not changed. A caller may retry the same
    /// reservation after the draft is resolved; skipping is not supersession.
    pub(super) async fn check_paid_opening_no_working_draft(
        tx: &mut Transaction<'_, Postgres>,
        chapter: PositiveId,
    ) -> Result<(), AuthorError> {
        let has_draft: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM chapter_working_drafts WHERE chapter_id=$1)",
        )
        .bind(chapter.get())
        .fetch_one(&mut **tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if has_draft {
            Err(AuthorError::Conflict)
        } else {
            Ok(())
        }
    }

    /// Finish an obsolete preparation after a normal verified author edit.
    /// The caller resolves the latest PAID head and retries with a fresh claim
    /// if its previous lease expired. The next plan is a later occurrence, not
    /// a replacement at this target with a reset budget.
    pub async fn supersede_paid_opening_after_edit(
        tx: &mut Transaction<'_, Postgres>,
        claim: &PaidOpeningSlotClaim,
        latest: ChapterVersionRef,
        reserved_free_version: PositiveId,
    ) -> Result<(), AuthorError> {
        Self::check_paid_opening_archive_provenance(tx, claim.book_id, latest).await?;
        PgAuthoring::lock_paid_opening_slot_for_commit(tx, claim).await?;
        let marked = sqlx::query(
            "WITH candidate AS (
                 SELECT book_id,policy_revision,target_at,chapter_id
                 FROM book_paid_opening_preparations
                 WHERE book_id=$1 AND policy_revision=$2
                   AND target_at=to_timestamp($3::bigint::double precision)
                   AND chapter_id=$4 AND reserved_free_version_id=$5
                   AND expected_paid_version_id<>$6 AND superseded_at IS NULL
                 FOR UPDATE
             ), closed AS (
                 UPDATE book_paid_free_opening_slots s
                 SET policy_invalidated_at=clock_timestamp()
                 FROM candidate p
                 WHERE s.book_id=p.book_id AND s.policy_revision=p.policy_revision
                   AND s.target_at=p.target_at AND s.claim_epoch=$7
                   AND s.policy_invalidated_at IS NULL AND s.closed_at IS NULL
                 RETURNING s.book_id,s.policy_revision,s.target_at,s.policy_invalidated_at
             )
             UPDATE book_paid_opening_preparations p
             SET superseded_at=s.policy_invalidated_at,superseded_by_paid_version_id=$6
             FROM closed s
             WHERE p.book_id=s.book_id AND p.policy_revision=s.policy_revision
               AND p.target_at=s.target_at AND p.chapter_id=$4
               AND p.reserved_free_version_id=$5",
        )
        .bind(claim.book_id)
        .bind(claim.policy_revision)
        .bind(claim.target_unix)
        .bind(latest.chapter_id.get())
        .bind(reserved_free_version.get())
        .bind(latest.version_id.get())
        .bind(claim.claim_epoch)
        .execute(&mut **tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if marked.rows_affected() == 1 {
            Ok(())
        } else {
            Err(AuthorError::Conflict)
        }
    }
}
