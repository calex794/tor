//! BOOK-06: explicit first publication of an entire reviewed FREE batch.
use super::{
    book_display_order::owner_revision,
    book_guest_reading::lock_session,
    chapter_bulk_schedule::{
        ids_by_number, unscheduled_drafts, valid_selection, BulkScheduleChapter,
    },
    chapter_outbox::enqueue_chapter_first_release,
    chapter_release::release_pending_free_chapter_tx,
    PgAuthoring,
};
use crate::services::authoring::AuthorError;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BulkFreePublishPreview {
    pub book_id: i64,
    pub chapters: Vec<BulkScheduleChapter>,
}

impl PgAuthoring {
    pub async fn preview_bulk_free_publish(
        &self,
        actor: i64,
        book: i64,
        numbers: &[i32],
    ) -> Result<BulkFreePublishPreview, AuthorError> {
        let as_ids: Vec<i64> = numbers.iter().map(|number| i64::from(*number)).collect();
        if actor <= 0 || book <= 0 || !valid_selection(&as_ids) {
            return Err(AuthorError::Invalid);
        }
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        owner_revision(&mut tx, actor, book, false).await?;
        let ids = ids_by_number(&mut tx, book, numbers).await?;
        let chapters = unscheduled_drafts(&mut tx, book, &ids).await?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(BulkFreePublishPreview {
            book_id: book,
            chapters,
        })
    }

    /// Revalidate the whole selection before writing any reader-visible state.
    /// The canonical release mutation and its outbox commit once for the batch.
    pub async fn apply_bulk_free_publish(
        &self,
        actor: i64,
        digest: &[u8; 32],
        expected: BulkFreePublishPreview,
    ) -> Result<usize, AuthorError> {
        let book = expected.book_id;
        let ids: Vec<_> = expected.chapters.iter().map(|row| row.chapter_id).collect();
        if actor <= 0 || book <= 0 || !valid_selection(&ids) {
            return Err(AuthorError::Invalid);
        }
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        if lock_session(&mut tx, digest).await? != actor {
            return Err(AuthorError::Forbidden);
        }
        owner_revision(&mut tx, actor, book, true).await?;
        let current = unscheduled_drafts(&mut tx, book, &ids).await?;
        if expected.chapters != current {
            return Err(AuthorError::Conflict);
        }
        for chapter in &current {
            release_pending_free_chapter_tx(
                &mut tx,
                actor,
                book,
                chapter.chapter_id,
                chapter.edit_revision,
                chapter.version_id,
            )
            .await?;
            enqueue_chapter_first_release(&mut tx, book, chapter.chapter_id, chapter.version_id)
                .await?;
        }
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(current.len())
    }
}
