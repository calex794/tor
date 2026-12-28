//! #1467: reserve an exact FREE edition identity, not a readable chapter.
//! No S3 calls, plaintext, grant, cap debit, or publication in this stage.
use super::PgPaidStorage;
use crate::{
    repositories::postgres::{PaidOpeningSlotClaim, PgAuthoring},
    services::authoring::AuthorError,
};
use sqlx::{PgPool, Postgres, Transaction};
use tor_contracts::paid_delivery::{ChapterVersionRef, PositiveId};

/// Metadata for the exact existing reservation under a live bound lease.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BoundPaidOpeningReservation {
    pub current: ChapterVersionRef,
    pub has_working_draft: bool,
    pub reserved_free_version: PositiveId,
    pub revised_paid_head: Option<ChapterVersionRef>,
}

impl PgPaidStorage {
    /// The configured executor reserves only under enabled, bound authority.
    /// No storage traffic takes place while these locks are held.
    pub async fn reserve_bound_paid_opening_free_version(
        tx: &mut Transaction<'_, Postgres>,
        claim: &PaidOpeningSlotClaim,
        current: ChapterVersionRef,
    ) -> Result<(i64, PositiveId), AuthorError> {
        Self::check_paid_opening_archive_provenance(tx, claim.book_id, current).await?;
        PgAuthoring::lock_paid_opening_slot_for_commit(tx, claim).await?;
        let (owner, authorization): (i64, i64) = sqlx::query_as(
            "SELECT a.owner_user_id,a.id FROM book_paid_opening_execution_caps cap
             JOIN book_paid_opening_authorizations a
               ON a.book_id=cap.book_id AND a.id=cap.authorization_id
             WHERE cap.book_id=$1 AND cap.policy_revision=$2 AND cap.authorization_id=$2
               AND cap.enabled AND cap.remaining_openings<>0 FOR SHARE OF cap",
        )
        .bind(claim.book_id)
        .bind(claim.policy_revision)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?
        .ok_or(AuthorError::Conflict)?;
        PgAuthoring::require_live_paid_opening_authorization(tx, claim.book_id, authorization)
            .await?;
        let reserved = Self::reserve_paid_opening_free_version(tx, claim, current).await?;
        Ok((owner, reserved))
    }

    /// Recover previously reserved work, never choose a new PAID chapter.
    /// The caller commits before provider I/O; execution still checks the
    /// exact current head, working draft and live policy under its own locks.
    pub async fn pending_bound_paid_opening_reservation(
        tx: &mut Transaction<'_, Postgres>,
        claim: &PaidOpeningSlotClaim,
    ) -> Result<Option<ChapterVersionRef>, AuthorError> {
        Ok(Self::inspect_bound_paid_opening_reservation(tx, claim)
            .await?
            .map(|work| work.current))
    }

    /// The caller can report a protected draft without touching provider data
    /// or trying a replacement chapter. Every successful execution still
    /// rechecks the draft under its original Book lock.
    pub async fn inspect_bound_paid_opening_reservation(
        tx: &mut Transaction<'_, Postgres>,
        claim: &PaidOpeningSlotClaim,
    ) -> Result<Option<BoundPaidOpeningReservation>, AuthorError> {
        PgAuthoring::require_live_paid_opening_authorization(
            tx,
            claim.book_id,
            claim.policy_revision,
        )
        .await?;
        PgAuthoring::lock_paid_opening_slot_for_commit(tx, claim).await?;
        let cap: Option<i32> = sqlx::query_scalar(
            "SELECT remaining_openings FROM book_paid_opening_execution_caps
             WHERE book_id=$1 AND policy_revision=$2 AND authorization_id=$2
               AND enabled AND remaining_openings<>0 FOR SHARE",
        )
        .bind(claim.book_id)
        .bind(claim.policy_revision)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if cap.is_none() {
            return Err(AuthorError::Conflict);
        }
        let pending: Option<(i64, i64, bool, i64, Option<i64>)> = sqlx::query_as(
            "SELECT p.chapter_id,p.expected_paid_version_id,
               EXISTS(SELECT 1 FROM chapter_working_drafts d WHERE d.chapter_id=p.chapter_id),
               p.reserved_free_version_id,
               (SELECT pub.version_id FROM chapter_publications pub
                WHERE pub.chapter_id=p.chapter_id AND pub.version_id<>p.expected_paid_version_id)
             FROM book_paid_opening_preparations p
             WHERE p.book_id=$1 AND p.policy_revision=$2
               AND p.target_at=to_timestamp($3::bigint::double precision)
               AND p.superseded_at IS NULL AND NOT EXISTS (
                 SELECT 1 FROM book_paid_opening_transition_receipts r
                 WHERE r.free_version_id=p.reserved_free_version_id
               )
             ORDER BY p.reserved_free_version_id LIMIT 1",
        )
        .bind(claim.book_id)
        .bind(claim.policy_revision)
        .bind(claim.target_unix)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        pending
            .map(|(chapter, version, has_working_draft, reserved, revised)| {
                let chapter_id = PositiveId::new(chapter).map_err(|_| AuthorError::Unavailable)?;
                let reference = |version| -> Result<ChapterVersionRef, AuthorError> {
                    Ok(ChapterVersionRef {
                        chapter_id,
                        version_id: PositiveId::new(version)
                            .map_err(|_| AuthorError::Unavailable)?,
                    })
                };
                Ok(BoundPaidOpeningReservation {
                    current: reference(version)?,
                    has_working_draft,
                    reserved_free_version: PositiveId::new(reserved)
                        .map_err(|_| AuthorError::Unavailable)?,
                    revised_paid_head: revised.map(reference).transpose()?,
                })
            })
            .transpose()
    }

    /// Find a committed exact reply before attempting reservation again. A
    /// different policy, epoch, chapter or prior edition is not a replay.
    pub async fn bound_paid_opening_replay_id(
        pool: &PgPool,
        claim: &PaidOpeningSlotClaim,
        current: ChapterVersionRef,
    ) -> Result<Option<i64>, AuthorError> {
        sqlx::query_scalar(
            "SELECT r.free_version_id FROM book_paid_opening_transition_receipts r
             JOIN book_paid_opening_preparations p ON p.reserved_free_version_id=r.free_version_id
             WHERE p.book_id=$1 AND p.policy_revision=$2 AND r.authorization_id=p.policy_revision
               AND p.target_at=to_timestamp($3::bigint::double precision)
               AND r.claim_epoch=$4 AND r.chapter_id=$5 AND r.paid_version_id=$6",
        )
        .bind(claim.book_id)
        .bind(claim.policy_revision)
        .bind(claim.target_unix)
        .bind(claim.claim_epoch)
        .bind(current.chapter_id.get())
        .bind(current.version_id.get())
        .fetch_optional(pool)
        .await
        .map_err(|_| AuthorError::Unavailable)
    }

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
        // Never mix the legacy copy writer and same-edition receipts within
        // one occurrence. Both writers own the same Book/Slot fences.
        let same_edition: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM chapter_tariff_transition_receipts
             WHERE book_id=$1 AND authorization_id=$2
               AND target_at=to_timestamp($3::bigint::double precision))",
        )
        .bind(claim.book_id)
        .bind(claim.policy_revision)
        .bind(claim.target_unix)
        .fetch_one(&mut **tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if same_edition {
            return Err(AuthorError::Conflict);
        }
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
                   AND NOT EXISTS (SELECT 1 FROM book_paid_opening_transition_receipts r
                                   WHERE r.free_version_id=reserved_free_version_id)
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
