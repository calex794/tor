//! S058: reversible author delay of an already released edition.
//! Keep the current publication pointer and every historical purchase pin.
use super::super::book_display_order::owner_revision;
use super::{lock_session, PgAuthoring};
use crate::{
    repositories::guest_prefix::enqueue_published_guest_prefix, services::authoring::AuthorError,
};
use sqlx::{Postgres, Transaction};

#[derive(Debug, sqlx::FromRow)]
pub struct RepublicationState {
    pub title: String,
    pub revision: i64,
    pub version_id: i64,
    pub pending: bool,
}

impl PgAuthoring {
    /// Owner metadata only. The POST repeats every check under the book lock.
    pub async fn owned_republication_state(
        &self,
        actor: i64,
        book: i64,
        chapter: i64,
    ) -> Result<Option<RepublicationState>, AuthorError> {
        sqlx::query_as(concat!(
            "SELECT c.title,c.edit_revision AS revision,p.version_id,
                    c.author_republication_pending AS pending
             FROM books b JOIN chapters c ON c.book_id=b.id
             JOIN chapter_publications p ON p.chapter_id=c.id
             JOIN users u ON u.id=b.owner_user_id AND u.account_state='active'
             WHERE b.id=$1 AND b.owner_user_id=$2 AND c.id=$3
               AND b.visibility='public' AND b.visibility_status='active'
               AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
               AND NOT b.admin_hold AND NOT b.is_deleted
               AND NOT c.admin_hold AND NOT c.is_deleted AND c.author_draft_archived_at IS NULL
               AND (c.visibility='public' OR
                    (c.visibility='draft' AND c.author_republication_pending))
               AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
               AND NOT EXISTS (SELECT 1 FROM chapter_working_drafts d WHERE d.chapter_id=c.id)
               AND ",
            retained_ready!(),
        ))
        .bind(book)
        .bind(actor)
        .bind(chapter)
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| AuthorError::Unavailable)
    }

    /// Keep the exact existing edition, but close new reader and checkout
    /// access. A revision fence invalidates stale release/edit confirmations.
    pub async fn redelay_published_chapter(
        &self,
        actor: i64,
        digest: &[u8; 32],
        book: i64,
        chapter: i64,
        revision: i64,
        version: i64,
    ) -> Result<(), AuthorError> {
        if actor <= 0 || book <= 0 || chapter <= 0 || revision < 0 || version <= 0 {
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
        let active: bool = sqlx::query_scalar(
            "SELECT visibility='public' AND visibility_status='active' FROM books WHERE id=$1",
        )
        .bind(book)
        .fetch_one(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if !active {
            return Err(AuthorError::Conflict);
        }
        let changed = sqlx::query(concat!(
            "UPDATE chapters c SET visibility='draft',author_republication_pending=true,author_delayed_gap_slots=0,
                    edit_revision=c.edit_revision+1
             FROM chapter_publications p
             WHERE c.book_id=$1 AND c.id=$2 AND c.edit_revision=$3
               AND p.chapter_id=c.id AND p.version_id=$4
               AND c.visibility='public' AND NOT c.author_republication_pending
               AND NOT c.admin_hold AND NOT c.is_deleted AND c.author_draft_archived_at IS NULL
               AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
               AND NOT EXISTS (SELECT 1 FROM chapter_working_drafts d WHERE d.chapter_id=c.id)
               AND NOT EXISTS (SELECT 1 FROM chapter_scheduled_releases s
                    WHERE s.chapter_id=c.id AND s.status IN ('pending','claimed'))
               AND ",
            retained_ready!(),
        ))
        .bind(book)
        .bind(chapter)
        .bind(revision)
        .bind(version)
        .execute(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if changed.rows_affected() != 1 {
            return Err(AuthorError::Conflict);
        }
        // Re-evaluate a formerly blocked head once. Never consume a slot or
        // change a live lease; its existing final frontier check stays valid.
        sqlx::query(
            "UPDATE book_delayed_publication_occurrences o
             SET status='pending',chapter_id=NULL,completed_at=NULL,last_error_code=NULL
             FROM book_delayed_publication_settings s
             WHERE s.book_id=$1 AND s.enabled AND o.book_id=s.book_id
               AND o.schedule_revision=s.schedule_revision AND o.target_at=s.next_slot_at
               AND o.slot_index=s.next_slot_index AND o.status='blocked'",
        )
        .bind(book)
        .execute(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(())
    }
}

/// Caller holds Book and has revalidated the canonical frontier and runtime
/// scope. Do not write first-release facts, overwrite the published_at time,
/// change purchase pins or allocate a new version.
pub(super) async fn release_retained_tx(
    tx: &mut Transaction<'_, Postgres>,
    book: i64,
    chapter: i64,
    revision: i64,
    version: i64,
) -> Result<(), AuthorError> {
    let changed = sqlx::query(concat!(
        "UPDATE chapters c SET visibility='public',author_republication_pending=false,author_delayed_gap_slots=0,
                edit_revision=c.edit_revision+1
         FROM chapter_publications p
         WHERE c.book_id=$1 AND c.id=$2 AND c.edit_revision=$3
           AND p.chapter_id=c.id AND p.version_id=$4
           AND c.visibility='draft' AND c.author_republication_pending
           AND NOT c.admin_hold AND NOT c.is_deleted AND c.author_draft_archived_at IS NULL
           AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
           AND NOT EXISTS (SELECT 1 FROM chapter_working_drafts d WHERE d.chapter_id=c.id)
           AND NOT EXISTS (SELECT 1 FROM chapter_scheduled_releases s
                WHERE s.chapter_id=c.id AND s.status IN ('pending','claimed'))
           AND ",
        retained_ready!(),
    ))
    .bind(book)
    .bind(chapter)
    .bind(revision)
    .bind(version)
    .execute(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    if changed.rows_affected() != 1 {
        return Err(AuthorError::Conflict);
    }
    enqueue_published_guest_prefix(tx, book, chapter, version).await
}
