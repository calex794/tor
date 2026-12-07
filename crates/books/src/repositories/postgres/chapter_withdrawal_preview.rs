//! BOOK-07: inspect an exact published selection without withdrawing anything.
use super::{book_display_order::owner_revision, book_guest_reading::lock_session, PgAuthoring};
use crate::services::authoring::AuthorError;
use std::collections::BTreeSet;

const MAX_PREVIEW_CHAPTERS: usize = 100;

#[derive(Clone, Debug, Eq, PartialEq, sqlx::FromRow)]
pub struct PublishedWithdrawalImpact {
    pub chapter_id: i64,
    pub chapter_no: i32,
    pub edit_revision: i64,
    pub published_version_id: i64,
    /// Historical facts, not a count or assertion of current access.
    pub has_purchase_history: bool,
    pub has_saved_free_pin: bool,
    pub has_layer_free_archive: bool,
    pub has_working_draft: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PublishedWithdrawalPreview {
    pub book_id: i64,
    pub toc_revision: i64,
    pub chapters: Vec<PublishedWithdrawalImpact>,
}

impl PgAuthoring {
    /// Owner-only and read-only. This is not a permission token or a promise
    /// that all historical delivery paths can survive ordinary withdrawal.
    pub async fn preview_published_chapter_withdrawal(
        &self,
        actor: i64,
        digest: &[u8; 32],
        book: i64,
        numbers: &[i32],
    ) -> Result<PublishedWithdrawalPreview, AuthorError> {
        if actor <= 0
            || book <= 0
            || numbers.is_empty()
            || numbers.len() > MAX_PREVIEW_CHAPTERS
            || numbers.iter().any(|number| *number <= 0)
            || numbers.iter().collect::<BTreeSet<_>>().len() != numbers.len()
        {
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
        let toc_revision = owner_revision(&mut tx, actor, book, false).await?;
        let chapters: Vec<PublishedWithdrawalImpact> = sqlx::query_as(
            "SELECT c.id AS chapter_id,c.chapter_no,c.edit_revision,
                 p.version_id AS published_version_id,
                 EXISTS (SELECT 1 FROM chapter_purchase_facts f WHERE f.chapter_id=c.id)
                     AS has_purchase_history,
                 EXISTS (SELECT 1 FROM reader_saved_free_chapters f WHERE f.chapter_id=c.id)
                     AS has_saved_free_pin,
                 EXISTS (SELECT 1 FROM book_layer_free_archive_versions f WHERE f.chapter_id=c.id)
                     AS has_layer_free_archive,
                 EXISTS (SELECT 1 FROM chapter_working_drafts d WHERE d.chapter_id=c.id)
                     AS has_working_draft
             FROM books b JOIN chapters c ON c.book_id=b.id
             JOIN chapter_publications p ON p.chapter_id=c.id
             WHERE b.id=$1 AND c.chapter_no=ANY($2)
               AND b.visibility='public' AND b.visibility_status='active'
               AND c.visibility='public' AND c.author_draft_archived_at IS NULL
               AND NOT c.is_deleted AND NOT c.admin_hold
               AND (c.reader_released_at IS NULL OR c.reader_released_at<=clock_timestamp())
             ORDER BY c.chapter_no,c.id FOR SHARE OF c,p",
        )
        .bind(book)
        .bind(numbers)
        .fetch_all(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if chapters.len() != numbers.len() {
            return Err(AuthorError::Conflict);
        }
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(PublishedWithdrawalPreview {
            book_id: book,
            toc_revision,
            chapters,
        })
    }
}
