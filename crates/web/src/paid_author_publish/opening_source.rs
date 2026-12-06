//! Exact bodyless PAID-to-FREE copy preparation. No route or runtime hook.
use super::PgPaidAuthorPublisher;
use crate::free_author_publish::PgFreeAuthorPublisher;
use tor_books::{repositories::postgres::PaidOpeningSlotClaim, services::authoring::AuthorError};
use tor_contracts::paid_delivery::{ChapterVersionRef, PositiveId};
use tor_storage::services::{free_chapter::FreeChapterStore, provider::PrivateObjectStore};

impl<P: PrivateObjectStore> PgPaidAuthorPublisher<P> {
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
            .await
    }
}
