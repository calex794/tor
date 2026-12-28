//! Atomic single-text promotion; not wired into an active policy or worker.
use super::{PaidOpeningTransaction, PgPaidStorage};
use crate::{
    repositories::{
        guest_prefix::enqueue_published_guest_prefix,
        postgres::{PaidOpeningSlotClaim, PgAuthoring},
        version_shape,
    },
    services::{authoring::AuthorError, paid_asset_markers::referenced_private_image_ids},
};
use sha2::{Digest, Sha256};
use sqlx::{PgPool, Postgres, Transaction};
use tor_contracts::paid_delivery::{ChapterVersionRef, PositiveId};

impl PgPaidStorage {
    /// This only recognizes exactly the previously settled occurrence and IDs.
    /// No slot renewal, reader grant, or debit on repetition.
    pub async fn replayed_paid_single_opening(
        pool: &PgPool,
        claim: &PaidOpeningSlotClaim,
        current: ChapterVersionRef,
        reserved: PositiveId,
        require_bound: bool,
    ) -> Result<bool, AuthorError> {
        sqlx::query_scalar(
            "SELECT EXISTS (
                 SELECT 1 FROM book_paid_opening_transition_receipts r
                 JOIN book_paid_opening_preparations p ON p.reserved_free_version_id=r.free_version_id
                 WHERE p.book_id=$1 AND p.policy_revision=$2
                   AND p.target_at=to_timestamp($3::bigint::double precision)
                   AND r.claim_epoch=$4 AND r.chapter_id=$5 AND r.paid_version_id=$6
                   AND r.free_version_id=$7
                   AND (NOT $8 OR r.authorization_id=p.policy_revision)
             )",
        )
        .bind(claim.book_id)
        .bind(claim.policy_revision)
        .bind(claim.target_unix)
        .bind(claim.claim_epoch)
        .bind(current.chapter_id.get())
        .bind(current.version_id.get())
        .bind(reserved.get())
        .bind(require_bound)
        .fetch_one(pool)
        .await
        .map_err(|_| AuthorError::Unavailable)
    }

    /// G has independently fetched the exact bytes immediately before this
    /// transaction. B rechecks the digest, live occurrence, rights provenance,
    /// cap and working-draft exclusion while holding Book -> Slot locks.
    #[doc(hidden)]
    pub async fn finalize_paid_single_opening(
        tx: PaidOpeningTransaction,
        claim: &PaidOpeningSlotClaim,
        current: ChapterVersionRef,
        reserved: PositiveId,
        bucket: &str,
        markdown: &str,
    ) -> Result<(), AuthorError> {
        Self::finalize_paid_single_opening_inner(
            tx, claim, current, reserved, bucket, markdown, false,
        )
        .await
    }

    /// The configured worker must use this entry; no unbound cap can publish.
    pub async fn finalize_bound_paid_single_opening(
        tx: PaidOpeningTransaction,
        claim: &PaidOpeningSlotClaim,
        current: ChapterVersionRef,
        reserved: PositiveId,
        bucket: &str,
        markdown: &str,
    ) -> Result<(), AuthorError> {
        Self::finalize_paid_single_opening_inner(
            tx, claim, current, reserved, bucket, markdown, true,
        )
        .await
    }

    async fn finalize_paid_single_opening_inner(
        mut tx: PaidOpeningTransaction,
        claim: &PaidOpeningSlotClaim,
        current: ChapterVersionRef,
        reserved: PositiveId,
        bucket: &str,
        markdown: &str,
        require_bound: bool,
    ) -> Result<(), AuthorError> {
        if let Err(error) = Self::apply_paid_single_opening(
            &mut tx,
            claim,
            current,
            reserved,
            bucket,
            markdown,
            require_bound,
        )
        .await
        {
            tx.rollback().await.map_err(|_| AuthorError::Unavailable)?;
            return Err(error);
        }
        tx.commit().await.map_err(|_| AuthorError::Unavailable)
    }

    async fn apply_paid_single_opening(
        tx: &mut Transaction<'_, Postgres>,
        claim: &PaidOpeningSlotClaim,
        current: ChapterVersionRef,
        reserved: PositiveId,
        bucket: &str,
        markdown: &str,
        require_bound: bool,
    ) -> Result<(), AuthorError> {
        let edition =
            Self::load_paid_opening_single_source(tx, claim, current, reserved, bucket).await?;
        let sha: [u8; 32] = Sha256::digest(markdown.as_bytes()).into();
        if edition.sha256 != sha
            || edition.size_bytes != markdown.len() as u64
            || !referenced_private_image_ids(markdown)
                .map_err(|_| AuthorError::Conflict)?
                .is_empty()
        {
            return Err(AuthorError::Conflict);
        }
        let size_bytes = i64::try_from(edition.size_bytes).map_err(|_| AuthorError::Conflict)?;
        let cap: Option<Option<i64>> = sqlx::query_scalar(
            "SELECT authorization_id FROM book_paid_opening_execution_caps
             WHERE book_id=$1 AND policy_revision=$2 AND enabled AND remaining_openings<>0
             FOR UPDATE",
        )
        .bind(claim.book_id)
        .bind(claim.policy_revision)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        let authorization = cap.ok_or(AuthorError::Conflict)?;
        if require_bound && authorization.is_none() {
            return Err(AuthorError::Conflict);
        }
        if let Some(authorization) = authorization {
            PgAuthoring::require_live_paid_opening_authorization(tx, claim.book_id, authorization)
                .await?;
        }
        let chapter = current.chapter_id.get();
        let paid = current.version_id.get();
        let free = reserved.get();
        let changed = sqlx::query(
            "UPDATE chapters c SET access_level='free',price_amount=0,edit_revision=edit_revision+1
             WHERE c.id=$1 AND c.book_id=$2 AND c.access_level='paid' AND c.price_amount>0
               AND NOT c.admin_hold AND NOT c.is_deleted
               AND NOT EXISTS (SELECT 1 FROM chapter_working_drafts d WHERE d.chapter_id=c.id)
               AND EXISTS (SELECT 1 FROM chapter_publications p WHERE p.chapter_id=c.id AND p.version_id=$3)",
        )
        .bind(chapter)
        .bind(claim.book_id)
        .bind(paid)
        .execute(&mut **tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if changed.rows_affected() != 1 {
            return Err(AuthorError::Conflict);
        }
        sqlx::query(
            "INSERT INTO chapter_versions(id,chapter_id,version_no,content_sha256)
             SELECT $1,$2,COALESCE(max(version_no),0)+1,$3 FROM chapter_versions WHERE chapter_id=$2",
        )
        .bind(free)
        .bind(chapter)
        .bind(sha.as_slice())
        .execute(&mut **tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        version_shape::insert(tx, chapter, free, markdown).await?;
        sqlx::query(
            "INSERT INTO free_chapter_storage_objects(chapter_id,version_id,bucket,object_key,sha256,size_bytes)
             VALUES($1,$2,$3,'private/free-chapters/' || $1::text || '/' || $2::text || '.md',$4,$5)",
        )
        .bind(chapter)
        .bind(free)
        .bind(bucket)
        .bind(sha.as_slice())
        .bind(size_bytes)
        .execute(&mut **tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        let swapped = sqlx::query(
            "UPDATE chapter_publications SET version_id=$1 WHERE chapter_id=$2 AND version_id=$3",
        )
        .bind(free)
        .bind(chapter)
        .bind(paid)
        .execute(&mut **tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if swapped.rows_affected() != 1 {
            return Err(AuthorError::Conflict);
        }
        sqlx::query(
            "INSERT INTO book_paid_opening_transition_receipts
                 (free_version_id,chapter_id,paid_version_id,claim_epoch,authorization_id)
             VALUES($1,$2,$3,$4,$5)",
        )
        .bind(free)
        .bind(chapter)
        .bind(paid)
        .bind(claim.claim_epoch)
        .bind(authorization)
        .execute(&mut **tx)
        .await
        .map_err(|_| AuthorError::Conflict)?;
        let cap_debited = sqlx::query(
            "UPDATE book_paid_opening_execution_caps
             SET remaining_openings=CASE WHEN remaining_openings=-1 THEN -1 ELSE remaining_openings-1 END
             WHERE book_id=$1 AND policy_revision=$2 AND enabled AND remaining_openings<>0",
        )
        .bind(claim.book_id)
        .bind(claim.policy_revision)
        .execute(&mut **tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if cap_debited.rows_affected() != 1 {
            return Err(AuthorError::Conflict);
        }
        PgAuthoring::lock_paid_opening_slot_for_commit(tx, claim).await?;
        let counted = sqlx::query(
            "UPDATE book_paid_free_opening_slots s
             SET verified_chapters=s.verified_chapters+1,
                 closed_at=CASE WHEN s.verified_chapters+1=s.planned_chapters OR cap.remaining_openings=0
                                THEN clock_timestamp() ELSE NULL END
             FROM book_paid_opening_execution_caps cap
             WHERE s.book_id=$1 AND s.policy_revision=$2
               AND s.target_at=to_timestamp($3::bigint::double precision)
               AND s.claim_epoch=$4 AND s.verified_chapters=$5 AND s.verified_chapters<s.planned_chapters
               AND s.closed_at IS NULL AND s.policy_invalidated_at IS NULL
               AND s.lease_expires_at>clock_timestamp()
               AND cap.book_id=s.book_id AND cap.policy_revision=s.policy_revision",
        )
        .bind(claim.book_id)
        .bind(claim.policy_revision)
        .bind(claim.target_unix)
        .bind(claim.claim_epoch)
        .bind(claim.verified_chapters)
        .execute(&mut **tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if counted.rows_affected() != 1 {
            return Err(AuthorError::Conflict);
        }
        enqueue_published_guest_prefix(tx, claim.book_id, chapter, free).await?;
        Ok(())
    }
}
