//! Exact bodyless PAID-to-FREE copy preparation. No route or runtime hook.
use super::{PgPaidAuthorPublisher, PgPaidStorage};
use crate::free_author_publish::PgFreeAuthorPublisher;
use tor_books::{
    repositories::postgres::{PaidOpeningSlotClaim, PgAuthoring},
    services::authoring::AuthorError,
};
use tor_contracts::paid_delivery::{ChapterVersionRef, PositiveId};
use tor_storage::services::{free_chapter::FreeChapterStore, provider::PrivateObjectStore};

/// One previously claimed occurrence step. This is not a chapter selector.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BoundPaidOpeningStep {
    Opened { free_version_id: i64 },
    ClosedEmpty,
    SupersededAfterEdit,
    WorkingDraftBlocksReservedChapter,
    PaidChaptersRemain,
}

impl<P: PrivateObjectStore> PgPaidAuthorPublisher<P> {
    /// Resume one exact reserve, retire it after a verified author edit, or
    /// finish a provably empty slot. If PAID chapters remain, stop without
    /// selecting or changing them. No production timer or poller calls this.
    pub async fn resume_or_close_bound_paid_opening_one<F: FreeChapterStore>(
        &self,
        opening: &PgFreeAuthorPublisher<F>,
        claim: &PaidOpeningSlotClaim,
    ) -> Result<BoundPaidOpeningStep, AuthorError> {
        let pool = self.catalog.pool();
        let mut tx = pool.begin().await.map_err(|_| AuthorError::Unavailable)?;
        let pending = PgPaidStorage::inspect_bound_paid_opening_reservation(&mut tx, claim).await?;
        if let Some(work) = pending {
            if let Some(latest) = work.revised_paid_head {
                PgPaidStorage::supersede_paid_opening_after_edit(
                    &mut tx,
                    claim,
                    latest,
                    work.reserved_free_version,
                )
                .await?;
                tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
                return Ok(BoundPaidOpeningStep::SupersededAfterEdit);
            }
            tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
            if work.has_working_draft {
                return Ok(BoundPaidOpeningStep::WorkingDraftBlocksReservedChapter);
            }
            let free_version_id = self
                .execute_bound_paid_opening_single(opening, claim, work.current)
                .await?;
            return Ok(BoundPaidOpeningStep::Opened { free_version_id });
        }
        let closed =
            PgAuthoring::close_bound_paid_opening_if_no_paid_chapters(&mut tx, claim).await?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        if closed {
            Ok(BoundPaidOpeningStep::ClosedEmpty)
        } else {
            Ok(BoundPaidOpeningStep::PaidChaptersRemain)
        }
    }

    /// Execute one exact chapter chosen by trusted orchestration. The owner
    /// comes from the bound authorization, not a caller-supplied actor.
    /// No planner or runtime task invokes this dormant entry.
    pub async fn execute_bound_paid_opening_single<F: FreeChapterStore>(
        &self,
        opening: &PgFreeAuthorPublisher<F>,
        claim: &PaidOpeningSlotClaim,
        current: ChapterVersionRef,
    ) -> Result<i64, AuthorError> {
        let pool = self.catalog.pool();
        if let Some(id) = PgPaidStorage::bound_paid_opening_replay_id(&pool, claim, current).await?
        {
            return Ok(id);
        }
        let mut tx = pool.begin().await.map_err(|_| AuthorError::Unavailable)?;
        let (owner, reserved) =
            match PgPaidStorage::reserve_bound_paid_opening_free_version(&mut tx, claim, current)
                .await
            {
                Ok(reserved) => reserved,
                Err(AuthorError::Conflict) => {
                    tx.rollback().await.map_err(|_| AuthorError::Unavailable)?;
                    return PgPaidStorage::bound_paid_opening_replay_id(&pool, claim, current)
                        .await?
                        .ok_or(AuthorError::Conflict);
                }
                Err(error) => return Err(error),
            };
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        if let Err(error) = self
            .stage_owned_paid_opening_single(opening, owner, claim, current, reserved)
            .await
        {
            // Another exact attempt may have completed between reservation and
            // the owner/head read. Preserve that reply without rewriting bytes.
            return PgPaidStorage::bound_paid_opening_replay_id(&pool, claim, current)
                .await?
                .ok_or(error);
        }
        let version = opening
            .promote_bound_paid_opening_single(claim, current, reserved)
            .await?;
        Ok(version)
    }

    /// An already reserved, exact new FREE edition can be staged from the
    /// configured private PAID store. The existing source reader encounters
    /// live owner/head checks before and after the verified ciphertext GET.
    /// No source bytes leave this operation except to the trusted FREE stager.
    /// No fallback to a PG body, signed URL or caller-supplied Markdown.
    pub async fn stage_owned_paid_opening_single<F: FreeChapterStore>(
        &self,
        opening: &PgFreeAuthorPublisher<F>,
        owner: i64,
        claim: &PaidOpeningSlotClaim,
        current: ChapterVersionRef,
        reserved_free: PositiveId,
    ) -> Result<(), AuthorError> {
        let markdown = self
            .registry
            .owned_current_paid_markdown(
                owner,
                claim.book_id,
                current,
                &self.bucket,
                &self.store,
                &self.keyring,
            )
            .await
            .map_err(|_| AuthorError::Unavailable)?
            .ok_or(AuthorError::Missing)?;
        // Staging reacquires the Book and Slot locks, rejects old leases,
        // new drafts and private images, and requires the original digest.
        opening
            .stage_paid_opening_single_text(claim, current, reserved_free, markdown.as_str())
            .await?;
        Ok(())
    }
}
