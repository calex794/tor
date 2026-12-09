//! BOOK-06: one reviewed deadline for a bounded set of unpublished FREE editions.
use super::{book_display_order::owner_revision, book_guest_reading::lock_session, PgAuthoring};
use crate::services::authoring::AuthorError;
use serde::{Deserialize, Serialize};
use sqlx::{Postgres, Transaction};

pub const MAX_BULK_SCHEDULE: usize = 100;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BulkScheduleChapter {
    pub chapter_id: i64,
    pub chapter_no: i32,
    pub edit_revision: i64,
    pub version_id: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BulkFreeSchedulePreview {
    pub book_id: i64,
    pub deadline_epoch: i64,
    pub chapters: Vec<BulkScheduleChapter>,
}

pub(super) fn valid_selection(ids: &[i64]) -> bool {
    if !(2..=MAX_BULK_SCHEDULE).contains(&ids.len()) || ids.iter().any(|id| *id <= 0) {
        return false;
    }
    let mut sorted = ids.to_vec();
    sorted.sort_unstable();
    sorted.windows(2).all(|pair| pair[0] != pair[1])
}

pub(super) async fn validate_deadline(
    tx: &mut Transaction<'_, Postgres>,
    epoch: i64,
) -> Result<(), AuthorError> {
    let valid: bool = sqlx::query_scalar(
        "SELECT $1 > EXTRACT(EPOCH FROM clock_timestamp() + interval '60 seconds')::bigint
             AND $1 <= EXTRACT(EPOCH FROM clock_timestamp() + interval '365 days')::bigint",
    )
    .bind(epoch)
    .fetch_one(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    if valid {
        return Ok(());
    }
    Err(AuthorError::Invalid)
}

pub(super) async fn ids_by_number(
    tx: &mut Transaction<'_, Postgres>,
    book: i64,
    numbers: &[i32],
) -> Result<Vec<i64>, AuthorError> {
    let ids: Vec<i64> = sqlx::query_scalar(
        "SELECT id FROM chapters WHERE book_id=$1 AND chapter_no=ANY($2) ORDER BY id",
    )
    .bind(book)
    .bind(numbers)
    .fetch_all(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    if ids.len() != numbers.len() {
        return Err(AuthorError::Missing);
    }
    Ok(ids)
}

pub(super) async fn unscheduled_drafts(
    tx: &mut Transaction<'_, Postgres>,
    book: i64,
    ids: &[i64],
) -> Result<Vec<BulkScheduleChapter>, AuthorError> {
    let rows: Vec<(i64, i32, i64, i64)> = sqlx::query_as(
        "SELECT c.id,c.chapter_no,c.edit_revision,d.version_id FROM chapters c
         JOIN books b ON b.id=c.book_id
         JOIN chapter_working_drafts d ON d.chapter_id=c.id
         WHERE c.book_id=$1 AND c.id=ANY($2) AND b.visibility='public'
           AND b.visibility_status='active' AND NOT b.admin_hold AND NOT b.is_deleted
           AND c.visibility='draft' AND c.access_level='free' AND c.price_amount=0
           AND NOT c.admin_hold AND NOT c.is_deleted AND c.author_draft_archived_at IS NULL
           AND NOT EXISTS(SELECT 1 FROM chapter_scheduled_releases s WHERE s.chapter_id=c.id)
         ORDER BY c.id FOR SHARE OF c,d",
    )
    .bind(book)
    .bind(ids)
    .fetch_all(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    if rows.len() != ids.len() {
        return Err(AuthorError::Conflict);
    }
    Ok(rows
        .into_iter()
        .map(
            |(chapter_id, chapter_no, edit_revision, version_id)| BulkScheduleChapter {
                chapter_id,
                chapter_no,
                edit_revision,
                version_id,
            },
        )
        .collect())
}

impl PgAuthoring {
    pub async fn preview_bulk_free_schedule(
        &self,
        actor: i64,
        book: i64,
        ids: &[i64],
        deadline_epoch: i64,
    ) -> Result<BulkFreeSchedulePreview, AuthorError> {
        if actor <= 0 || book <= 0 || !valid_selection(ids) {
            return Err(AuthorError::Invalid);
        }
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        owner_revision(&mut tx, actor, book, false).await?;
        validate_deadline(&mut tx, deadline_epoch).await?;
        let chapters = unscheduled_drafts(&mut tx, book, ids).await?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(BulkFreeSchedulePreview {
            book_id: book,
            deadline_epoch,
            chapters,
        })
    }

    /// Resolve canonical numbers and deadline into a frozen, owner-scoped plan.
    pub async fn preview_bulk_free_schedule_by_number(
        &self,
        actor: i64,
        book: i64,
        numbers: &[i32],
        utc: &str,
    ) -> Result<BulkFreeSchedulePreview, AuthorError> {
        let as_ids: Vec<i64> = numbers.iter().map(|number| i64::from(*number)).collect();
        if actor <= 0
            || book <= 0
            || !valid_selection(&as_ids)
            || utc.len() != 16
            || !utc.bytes().enumerate().all(|(index, byte)| match index {
                4 | 7 => byte == b'-',
                10 => byte == b'T',
                13 => byte == b':',
                _ => byte.is_ascii_digit(),
            })
        {
            return Err(AuthorError::Invalid);
        }
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        owner_revision(&mut tx, actor, book, false).await?;
        let epoch = sqlx::query_scalar(
            "SELECT EXTRACT(EPOCH FROM ($1::timestamp AT TIME ZONE 'UTC'))::bigint",
        )
        .bind(utc)
        .fetch_one(&mut *tx)
        .await
        .map_err(|_| AuthorError::Invalid)?;
        validate_deadline(&mut tx, epoch).await?;
        let ids = ids_by_number(&mut tx, book, numbers).await?;
        let chapters = unscheduled_drafts(&mut tx, book, &ids).await?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(BulkFreeSchedulePreview {
            book_id: book,
            deadline_epoch: epoch,
            chapters,
        })
    }

    pub async fn apply_bulk_free_schedule(
        &self,
        actor: i64,
        digest: &[u8; 32],
        expected: BulkFreeSchedulePreview,
    ) -> Result<u64, AuthorError> {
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
        validate_deadline(&mut tx, expected.deadline_epoch).await?;
        let current = unscheduled_drafts(&mut tx, book, &ids).await?;
        if current != expected.chapters {
            return Err(AuthorError::Conflict);
        }
        let versions: Vec<_> = current.iter().map(|row| row.version_id).collect();
        let edits: Vec<_> = current.iter().map(|row| row.edit_revision).collect();
        let count = sqlx::query(
            "INSERT INTO chapter_scheduled_releases
               (chapter_id,book_id,owner_user_id,version_id,expected_revision,scheduled_at)
             SELECT selected.id,$1,$2,selected.version_id,selected.edit_revision,
                    to_timestamp($3::double precision)
             FROM unnest($4::BIGINT[],$5::BIGINT[],$6::BIGINT[])
               AS selected(id,version_id,edit_revision)
             ON CONFLICT(chapter_id) DO NOTHING",
        )
        .bind(book)
        .bind(actor)
        .bind(expected.deadline_epoch)
        .bind(&ids[..])
        .bind(&versions[..])
        .bind(&edits[..])
        .execute(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?
        .rows_affected();
        if count != current.len() as u64 {
            return Err(AuthorError::Conflict);
        }
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(count)
    }
}
