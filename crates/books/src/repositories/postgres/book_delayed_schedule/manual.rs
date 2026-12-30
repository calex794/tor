//! S058: release the exact edition offered to the owner, never the next
//! chapter that happens to be first on a replay. Do not spend a time slot.
use super::super::{
    book_display_order::owner_revision, chapter_outbox::enqueue_chapter_first_release,
    chapter_release::release_pending_free_chapter_tx,
};
use super::republication::release_retained_tx;
use super::{lock_session, PgAuthoring};
use crate::repositories::paid_storage::scheduled::release_staged_paid_chapter_tx;
use crate::services::authoring::AuthorError;
use sqlx::{Postgres, Transaction};

#[derive(Debug, sqlx::FromRow)]
pub struct QueueHead {
    pub chapter_id: i64,
    pub number: i32,
    pub title: String,
    pub revision: i64,
    pub version_id: Option<i64>,
    pub paid: bool,
    pub republishing: bool,
}

// Check eligibility after ordering. A missing working edition, an unverified
// object or an older individual deadline must never promote the next chapter.
async fn head(
    tx: &mut Transaction<'_, Postgres>,
    book: i64,
) -> Result<Option<QueueHead>, AuthorError> {
    sqlx::query_as(concat!(
        "SELECT c.id AS chapter_id,c.chapter_no AS number,c.title,
                c.edit_revision AS revision,c.access_level='paid' AS paid,
                c.author_republication_pending AS republishing,
                CASE WHEN c.visibility='draft' AND NOT c.admin_hold
                  AND (c.reader_released_at IS NULL
                    OR c.reader_released_at<=clock_timestamp())
                  AND NOT EXISTS (SELECT 1 FROM chapter_scheduled_releases s
                    WHERE s.chapter_id=c.id AND s.status IN ('pending','claimed'))
                THEN CASE WHEN c.author_republication_pending AND ",
        retained_ready!(),
        " THEN p.version_id
                  WHEN c.author_republication_pending OR p.version_id IS NOT NULL THEN NULL
                  WHEN c.access_level='free' AND c.price_amount=0 THEN d.version_id
                  WHEN c.access_level='paid' AND c.price_amount>0 THEN (
                    SELECT v.id FROM chapter_versions v
                    JOIN storage_objects o ON o.id=v.storage_object_id
                    JOIN chapter_reader_manifests m ON m.chapter_id=c.id
                      AND m.version_id=v.id AND m.storage_object_id=o.id
                    WHERE v.chapter_id=c.id AND v.version_no=c.edit_revision
                      AND o.state='attached' AND o.object_kind='chapter'
                      AND o.verified_at IS NOT NULL
                  ) END END AS version_id
         FROM chapters c
         LEFT JOIN chapter_publications p ON p.chapter_id=c.id
         LEFT JOIN chapter_working_drafts d ON d.chapter_id=c.id",
        first_waiting!("$1"),
        " FOR SHARE OF c",
    ))
    .bind(book)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)
}

impl PgAuthoring {
    pub async fn owned_queue_head(
        &self,
        actor: i64,
        book: i64,
    ) -> Result<Option<QueueHead>, AuthorError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        let public: Option<i64> = sqlx::query_scalar(
            "SELECT id FROM books WHERE id=$1 AND owner_user_id=$2 AND visibility='public'
               AND visibility_status='active' AND NOT admin_hold AND NOT is_deleted
               AND lifecycle_status NOT IN ('pending_deletion','ordinary_deleted') FOR SHARE",
        )
        .bind(book)
        .bind(actor)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        let first = if public.is_some() {
            head(&mut tx, book).await?
        } else {
            None
        };
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(first)
    }

    pub async fn release_queue_head(
        &self,
        actor: i64,
        digest: &[u8; 32],
        book: i64,
        expected: (i64, i64, i64),
        allow_paid: bool,
    ) -> Result<(), AuthorError> {
        let (chapter, rev, version) = expected;
        if chapter <= 0 || rev <= 0 || version <= 0 {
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
        let first = head(&mut tx, book).await?.ok_or(AuthorError::Conflict)?;
        if !active
            || first.chapter_id != chapter
            || first.revision != rev
            || first.version_id != Some(version)
        {
            return Err(AuthorError::Conflict);
        }
        if first.paid && !allow_paid {
            return Err(AuthorError::Unavailable);
        }
        if first.republishing {
            release_retained_tx(&mut tx, book, chapter, rev, version).await?;
        } else {
            if first.paid {
                release_staged_paid_chapter_tx(&mut tx, actor, book, chapter, rev, version).await?;
            } else {
                release_pending_free_chapter_tx(&mut tx, actor, book, chapter, rev, version)
                    .await?;
            }
            enqueue_chapter_first_release(&mut tx, book, chapter, version).await?;
        }
        // A terminal block for this chapter otherwise freezes the cursor.
        // Leave live leases alone: release revalidates the bound identity.
        sqlx::query(
            "UPDATE book_delayed_publication_occurrences o
             SET status='pending',chapter_id=NULL,completed_at=NULL,last_error_code=NULL
             FROM book_delayed_publication_settings s
             WHERE s.book_id=$1 AND s.enabled AND o.book_id=s.book_id
               AND o.schedule_revision=s.schedule_revision AND o.target_at=s.next_slot_at
               AND o.slot_index=s.next_slot_index AND o.chapter_id=$2 AND o.status='blocked'",
        )
        .bind(book)
        .bind(chapter)
        .execute(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(())
    }
}
