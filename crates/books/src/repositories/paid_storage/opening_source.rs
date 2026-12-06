//! Exact SINGLE staging for #1467. A recorded source is not published.
use super::PgPaidStorage;
use crate::{
    repositories::{
        free_s3_publish::VerifiedFreeImportEdition,
        postgres::{PaidOpeningSlotClaim, PgAuthoring},
    },
    services::authoring::AuthorError,
};
use sqlx::{Postgres, Transaction};
use tor_contracts::paid_delivery::{ChapterVersionRef, PositiveId};

impl PgPaidStorage {
    /// Historical verification is not a live storage read. Load the frozen
    /// identity for the configured bucket, then validate the live slot/head.
    pub async fn load_paid_opening_single_source(
        tx: &mut Transaction<'_, Postgres>,
        claim: &PaidOpeningSlotClaim,
        current: ChapterVersionRef,
        reserved: PositiveId,
        bucket: &str,
    ) -> Result<VerifiedFreeImportEdition, AuthorError> {
        let (sha, size) = sqlx::query_as::<_, (Vec<u8>, i64)>(
            "SELECT content_sha256, size_bytes FROM book_paid_opening_verified_single_sources
             WHERE reserved_free_version_id=$1 AND bucket=$2",
        )
        .bind(reserved.get())
        .bind(bucket)
        .fetch_optional(&mut **tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?
        .ok_or(AuthorError::Conflict)?;
        let sha256 = sha.try_into().map_err(|_| AuthorError::Conflict)?;
        let size_bytes = u64::try_from(size).map_err(|_| AuthorError::Conflict)?;
        Self::check_paid_opening_single_source(tx, claim, current, reserved, &sha256).await?;
        Ok(VerifiedFreeImportEdition {
            chapter_id: current.chapter_id.get(),
            version_id: reserved.get(),
            sha256,
            size_bytes,
        })
    }

    /// Compare the reserved identity and digest with the live PAID head.
    /// This slice handles exact text-only copies, not private illustrations.
    pub async fn check_paid_opening_single_source(
        tx: &mut Transaction<'_, Postgres>,
        claim: &PaidOpeningSlotClaim,
        current: ChapterVersionRef,
        reserved_free_version: PositiveId,
        sha256: &[u8; 32],
    ) -> Result<(), AuthorError> {
        Self::check_paid_opening_archive_provenance(tx, claim.book_id, current).await?;
        PgAuthoring::lock_paid_opening_slot_for_commit(tx, claim).await?;
        Self::check_paid_opening_no_working_draft(tx, current.chapter_id).await?;
        let exact: bool = sqlx::query_scalar(
            "SELECT EXISTS (
                 SELECT 1 FROM book_paid_opening_preparations p
                 JOIN chapter_versions v ON v.chapter_id=p.chapter_id
                   AND v.id=p.expected_paid_version_id
                 JOIN storage_objects o ON o.id=v.storage_object_id
                 WHERE p.book_id=$1 AND p.policy_revision=$2
                   AND p.target_at=to_timestamp($3::bigint::double precision)
                   AND p.chapter_id=$4 AND p.expected_paid_version_id=$5
                   AND p.reserved_free_version_id=$6
                   AND o.plaintext_sha256=$7 AND o.state='attached'
                   AND NOT EXISTS (
                     SELECT 1 FROM chapter_version_assets image
                     WHERE image.chapter_id=v.chapter_id AND image.version_id=v.id
                   )
             )",
        )
        .bind(claim.book_id)
        .bind(claim.policy_revision)
        .bind(claim.target_unix)
        .bind(current.chapter_id.get())
        .bind(current.version_id.get())
        .bind(reserved_free_version.get())
        .bind(sha256.as_slice())
        .fetch_one(&mut **tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if exact {
            Ok(())
        } else {
            Err(AuthorError::Conflict)
        }
    }

    /// Accept G's verified SINGLE metadata under the same live locks again.
    /// Never inserts into chapter_versions or the readable FREE registry.
    pub async fn record_paid_opening_single_source(
        tx: &mut Transaction<'_, Postgres>,
        claim: &PaidOpeningSlotClaim,
        current: ChapterVersionRef,
        bucket: &str,
        edition: &VerifiedFreeImportEdition,
    ) -> Result<(), AuthorError> {
        if edition.chapter_id != current.chapter_id.get() {
            return Err(AuthorError::Invalid);
        }
        let size = i64::try_from(edition.size_bytes).map_err(|_| AuthorError::Invalid)?;
        if !(1..=200_000).contains(&size) {
            return Err(AuthorError::Invalid);
        }
        let reserved = PositiveId::new(edition.version_id).map_err(|_| AuthorError::Invalid)?;
        Self::check_paid_opening_single_source(tx, claim, current, reserved, &edition.sha256)
            .await?;
        sqlx::query(
            "INSERT INTO book_paid_opening_verified_single_sources
                 (reserved_free_version_id,bucket,content_sha256,size_bytes)
             VALUES ($1,$2,$3,$4) ON CONFLICT (reserved_free_version_id) DO NOTHING",
        )
        .bind(edition.version_id)
        .bind(bucket)
        .bind(edition.sha256.as_slice())
        .bind(size)
        .execute(&mut **tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        let exact: bool = sqlx::query_scalar(
            "SELECT EXISTS (
                 SELECT 1 FROM book_paid_opening_verified_single_sources
                 WHERE reserved_free_version_id=$1 AND bucket=$2 AND content_sha256=$3 AND size_bytes=$4
             )",
        )
        .bind(edition.version_id)
        .bind(bucket)
        .bind(edition.sha256.as_slice())
        .bind(size)
        .fetch_one(&mut **tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if exact {
            Ok(())
        } else {
            Err(AuthorError::Conflict)
        }
    }
}
