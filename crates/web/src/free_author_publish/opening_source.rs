//! G verifies a private future FREE object; this module exposes no route.
use super::{
    map_storage, upload_and_verify, FreeChapterObject, FreeChapterStore, PgFreeAuthorPublisher,
};
use tor_books::{
    repositories::{
        free_s3_publish::VerifiedFreeImportEdition,
        paid_storage::{PaidOpeningTransaction, PgPaidStorage},
        postgres::PaidOpeningSlotClaim,
    },
    services::{authoring::AuthorError, paid_asset_markers::referenced_private_image_ids},
};
use tor_contracts::paid_delivery::{ChapterVersionRef, PositiveId};

impl<S: FreeChapterStore> PgFreeAuthorPublisher<S> {
    /// Unbound kernel witness for isolated tests. No runtime caller.
    #[doc(hidden)]
    pub async fn promote_paid_opening_single(
        &self,
        claim: &PaidOpeningSlotClaim,
        current: ChapterVersionRef,
        reserved: PositiveId,
    ) -> Result<i64, AuthorError> {
        self.promote_paid_opening_single_inner(claim, current, reserved, false)
            .await
    }

    /// Configured orchestration entry: a live bound cap is mandatory.
    pub async fn promote_bound_paid_opening_single(
        &self,
        claim: &PaidOpeningSlotClaim,
        current: ChapterVersionRef,
        reserved: PositiveId,
    ) -> Result<i64, AuthorError> {
        self.promote_paid_opening_single_inner(claim, current, reserved, true)
            .await
    }

    async fn promote_paid_opening_single_inner(
        &self,
        claim: &PaidOpeningSlotClaim,
        current: ChapterVersionRef,
        reserved: PositiveId,
        require_bound: bool,
    ) -> Result<i64, AuthorError> {
        let pool = self.repository.pool();
        if PgPaidStorage::replayed_paid_single_opening(
            pool,
            claim,
            current,
            reserved,
            require_bound,
        )
        .await?
        {
            return Ok(reserved.get());
        }
        let (tx, _, markdown) = match self
            .lock_fresh_paid_opening_single_bytes(claim, current, reserved)
            .await
        {
            Ok(fresh) => fresh,
            Err(AuthorError::Conflict) => {
                if PgPaidStorage::replayed_paid_single_opening(
                    pool,
                    claim,
                    current,
                    reserved,
                    require_bound,
                )
                .await?
                {
                    return Ok(reserved.get());
                }
                return Err(AuthorError::Conflict);
            }
            Err(error) => return Err(error),
        };
        if require_bound {
            PgPaidStorage::finalize_bound_paid_single_opening(
                tx,
                claim,
                current,
                reserved,
                &self.bucket,
                &markdown,
            )
            .await?;
        } else {
            PgPaidStorage::finalize_paid_single_opening(
                tx,
                claim,
                current,
                reserved,
                &self.bucket,
                &markdown,
            )
            .await?;
        }
        Ok(reserved.get())
    }

    /// Re-read exact private bytes and return a transaction still holding the
    /// live Book/Slot locks for the future atomic promotion. No PUT or release.
    pub async fn lock_fresh_paid_opening_single_source(
        &self,
        claim: &PaidOpeningSlotClaim,
        current: ChapterVersionRef,
        reserved: PositiveId,
    ) -> Result<(PaidOpeningTransaction, VerifiedFreeImportEdition), AuthorError> {
        let (tx, edition, _) = self
            .lock_fresh_paid_opening_single_bytes(claim, current, reserved)
            .await?;
        Ok((tx, edition))
    }

    async fn lock_fresh_paid_opening_single_bytes(
        &self,
        claim: &PaidOpeningSlotClaim,
        current: ChapterVersionRef,
        reserved: PositiveId,
    ) -> Result<(PaidOpeningTransaction, VerifiedFreeImportEdition, String), AuthorError> {
        let pool = self.repository.pool();
        let mut tx = pool.begin().await.map_err(|_| AuthorError::Unavailable)?;
        let candidate = PgPaidStorage::load_paid_opening_single_source(
            &mut tx,
            claim,
            current,
            reserved,
            &self.bucket,
        )
        .await?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        let object = FreeChapterObject::from_metadata(
            candidate.chapter_id,
            candidate.version_id,
            candidate.sha256,
            candidate.size_bytes,
        )
        .map_err(map_storage)?;
        // No DB locks during network I/O; no historical receipt can skip this GET.
        let bytes = self
            .store
            .get_verified(&object)
            .await
            .map_err(map_storage)?;
        let markdown = String::from_utf8(bytes).map_err(|_| AuthorError::Unavailable)?;
        let mut tx = pool.begin().await.map_err(|_| AuthorError::Unavailable)?;
        let current_source = PgPaidStorage::load_paid_opening_single_source(
            &mut tx,
            claim,
            current,
            reserved,
            &self.bucket,
        )
        .await?;
        if current_source.sha256 != candidate.sha256
            || current_source.size_bytes != candidate.size_bytes
        {
            return Err(AuthorError::Conflict);
        }
        Ok((tx, current_source, markdown))
    }

    /// Staging only. The caller must obtain the PAID text from its trusted
    /// verified owner source and resolve the current owner policy; an exact
    /// digest, version, Book/Slot locks and no private images are rechecked.
    pub async fn stage_paid_opening_single_text(
        &self,
        claim: &PaidOpeningSlotClaim,
        current: ChapterVersionRef,
        reserved_free_version: PositiveId,
        markdown: &str,
    ) -> Result<(), AuthorError> {
        if !referenced_private_image_ids(markdown)
            .map_err(|_| AuthorError::Conflict)?
            .is_empty()
        {
            return Err(AuthorError::Conflict);
        }
        let object = FreeChapterObject::for_markdown(
            current.chapter_id.get(),
            reserved_free_version.get(),
            markdown,
        )
        .map_err(map_storage)?;
        let pool = self.repository.pool();
        let mut tx = pool.begin().await.map_err(|_| AuthorError::Unavailable)?;
        PgPaidStorage::check_paid_opening_single_source(
            &mut tx,
            claim,
            current,
            reserved_free_version,
            object.sha256(),
        )
        .await?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        let key = object.key();
        self.reserve_s3_keys(&[&key]).await?;
        // Never hold database locks during PUT/GET. An edit or cancellation
        // during storage work can leave a private object but not its receipt.
        let verified = upload_and_verify(&self.store, &object, markdown)
            .await
            .map_err(map_storage)?;
        let stored = verified.object();
        let edition = VerifiedFreeImportEdition {
            chapter_id: stored.chapter_id(),
            version_id: stored.version_id(),
            sha256: *stored.sha256(),
            size_bytes: stored.size_bytes(),
        };
        let mut tx = pool.begin().await.map_err(|_| AuthorError::Unavailable)?;
        PgPaidStorage::record_paid_opening_single_source(
            &mut tx,
            claim,
            current,
            &self.bucket,
            &edition,
        )
        .await?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(())
    }
}
