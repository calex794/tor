//! BOOK-07: reversible owner archive for exact editions of never-released FREE drafts.
use super::{
    book_display_order::owner_revision,
    book_guest_reading::lock_session,
    chapter_bulk_schedule::{ids_by_number, valid_selection},
    PgAuthoring,
};
use crate::services::authoring::AuthorError;
use serde::{Deserialize, Serialize};
use sqlx::{Postgres, Row, Transaction};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BulkDraftArchiveAction {
    Archive,
    Restore,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewedAuthorDraft {
    pub chapter_id: i64,
    pub chapter_no: i32,
    pub edit_revision: i64,
    pub version_id: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BulkDraftArchivePreview {
    pub book_id: i64,
    pub action: BulkDraftArchiveAction,
    pub chapters: Vec<ReviewedAuthorDraft>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchivedAuthorDraft {
    pub chapter_no: i32,
    pub title: String,
}

fn valid_archive_selection(ids: &[i64]) -> bool {
    match ids {
        [one] => *one > 0,
        _ => valid_selection(ids),
    }
}

async fn selected_drafts(
    tx: &mut Transaction<'_, Postgres>,
    book: i64,
    ids: &[i64],
    action: BulkDraftArchiveAction,
) -> Result<Vec<ReviewedAuthorDraft>, AuthorError> {
    let rows: Vec<(i64, i32, i64, i64)> = sqlx::query_as(
        "SELECT c.id,c.chapter_no,c.edit_revision,d.version_id FROM chapters c
         JOIN books b ON b.id=c.book_id
         JOIN chapter_working_drafts d ON d.chapter_id=c.id
         WHERE c.book_id=$1 AND c.id=ANY($2) AND b.visibility='public'
           AND b.visibility_status='active'
           AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
           AND NOT b.admin_hold AND NOT b.is_deleted
           AND c.visibility='draft' AND c.access_level='free' AND c.price_amount=0
           AND NOT c.admin_hold AND NOT c.is_deleted
           AND (c.author_draft_archived_at IS NOT NULL)=$3
           AND NOT EXISTS (SELECT 1 FROM chapter_scheduled_releases s WHERE s.chapter_id=c.id
                           AND s.status NOT IN ('cancelled','stale'))
           AND NOT EXISTS (
               SELECT 1 FROM book_delayed_publication_occurrences o
               JOIN book_delayed_publication_settings settings ON settings.book_id=o.book_id
               WHERE o.book_id=c.book_id AND o.chapter_id=c.id
                 AND o.status IN ('pending','processing') AND settings.enabled
                 AND o.schedule_revision=settings.schedule_revision
                 AND o.target_at=settings.next_slot_at AND o.slot_index=settings.next_slot_index
           )
           AND NOT EXISTS (SELECT 1 FROM chapter_publications p WHERE p.chapter_id=c.id)
           AND NOT EXISTS (SELECT 1 FROM chapter_first_release_events e WHERE e.chapter_id=c.id)
           AND NOT EXISTS (SELECT 1 FROM chapter_purchase_facts p WHERE p.chapter_id=c.id)
           AND NOT EXISTS (SELECT 1 FROM reader_saved_free_chapters r WHERE r.chapter_id=c.id)
           AND NOT EXISTS (SELECT 1 FROM book_layer_free_archive_versions a WHERE a.chapter_id=c.id)
         ORDER BY c.id FOR SHARE OF c,d",
    )
    .bind(book)
    .bind(ids)
    .bind(action == BulkDraftArchiveAction::Restore)
    .fetch_all(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    if rows.len() != ids.len() {
        return Err(AuthorError::Conflict);
    }
    Ok(rows
        .into_iter()
        .map(
            |(chapter_id, chapter_no, edit_revision, version_id)| ReviewedAuthorDraft {
                chapter_id,
                chapter_no,
                edit_revision,
                version_id,
            },
        )
        .collect())
}

impl PgAuthoring {
    /// Owner metadata only, bounded keyset through the archive.
    pub async fn list_archived_author_drafts(
        &self,
        actor: i64,
        book: i64,
        after_number: i32,
    ) -> Result<Vec<ArchivedAuthorDraft>, AuthorError> {
        if actor <= 0 || book <= 0 || after_number < 0 {
            return Err(AuthorError::Invalid);
        }
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        owner_revision(&mut tx, actor, book, false).await?;
        let rows = sqlx::query(
            "SELECT chapter_no,title FROM chapters
             WHERE book_id=$1 AND chapter_no>$2 AND author_draft_archived_at IS NOT NULL
               AND NOT is_deleted AND NOT admin_hold
             ORDER BY chapter_no LIMIT 101",
        )
        .bind(book)
        .bind(after_number)
        .fetch_all(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        let result = rows
            .into_iter()
            .map(|r| {
                Ok(ArchivedAuthorDraft {
                    chapter_no: r.try_get("chapter_no")?,
                    title: r.try_get("title")?,
                })
            })
            .collect::<Result<Vec<_>, sqlx::Error>>()
            .map_err(|_| AuthorError::Unavailable)?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(result)
    }

    pub async fn preview_bulk_draft_archive(
        &self,
        actor: i64,
        book: i64,
        numbers: &[i32],
        action: BulkDraftArchiveAction,
    ) -> Result<BulkDraftArchivePreview, AuthorError> {
        let as_ids: Vec<i64> = numbers.iter().map(|number| i64::from(*number)).collect();
        if actor <= 0 || book <= 0 || !valid_archive_selection(&as_ids) {
            return Err(AuthorError::Invalid);
        }
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        owner_revision(&mut tx, actor, book, false).await?;
        let ids = ids_by_number(&mut tx, book, numbers).await?;
        let chapters = selected_drafts(&mut tx, book, &ids, action).await?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(BulkDraftArchivePreview {
            book_id: book,
            action,
            chapters,
        })
    }

    /// Never change chapter numbers, placement keys, rights, bodies or working
    /// pointers. Advance edit and TOC revisions so stale tabs cannot act.
    pub async fn apply_bulk_draft_archive(
        &self,
        actor: i64,
        digest: &[u8; 32],
        expected: BulkDraftArchivePreview,
    ) -> Result<u64, AuthorError> {
        let book = expected.book_id;
        let ids: Vec<_> = expected.chapters.iter().map(|row| row.chapter_id).collect();
        if actor <= 0 || book <= 0 || !valid_archive_selection(&ids) {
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
        let toc_revision = owner_revision(&mut tx, actor, book, true).await?;
        let current = selected_drafts(&mut tx, book, &ids, expected.action).await?;
        if expected.chapters != current {
            return Err(AuthorError::Conflict);
        }
        let count = sqlx::query(
            "UPDATE chapters
             SET author_draft_archived_at=CASE WHEN $3 THEN clock_timestamp() ELSE NULL END,
                 edit_revision=edit_revision+1
             WHERE book_id=$1 AND id=ANY($2)",
        )
        .bind(book)
        .bind(&ids[..])
        .bind(expected.action == BulkDraftArchiveAction::Archive)
        .execute(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?
        .rows_affected();
        if count != current.len() as u64 {
            return Err(AuthorError::Conflict);
        }
        let changed_book = sqlx::query(
            "UPDATE books SET chapter_display_order_revision=chapter_display_order_revision+1
             WHERE id=$1 AND chapter_display_order_revision=$2",
        )
        .bind(book)
        .bind(toc_revision)
        .execute(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?
        .rows_affected();
        if changed_book != 1 {
            return Err(AuthorError::Conflict);
        }
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(count)
    }
}
