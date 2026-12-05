//! BOOK-06: preview and atomically change a group of unclaimed FREE schedules.
use super::{
    book_display_order::owner_revision,
    book_guest_reading::lock_session,
    chapter_bulk_schedule::{ids_by_number, valid_selection, validate_deadline},
    PgAuthoring,
};
use crate::services::authoring::AuthorError;
use serde::{Deserialize, Serialize};
use sqlx::{Postgres, Row, Transaction};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum BulkScheduleChange {
    Cancel,
    Move { deadline_epoch: i64 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReviewedSchedule {
    pub chapter_id: i64,
    pub chapter_no: i32,
    pub version_id: i64,
    pub edit_revision: i64,
    pub scheduled_epoch: i64,
    pub claim_generation: i64,
    pub updated_epoch_us: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BulkScheduleChangePreview {
    pub book_id: i64,
    pub change: BulkScheduleChange,
    pub schedules: Vec<ReviewedSchedule>,
}

async fn scheduled_selection(
    tx: &mut Transaction<'_, Postgres>,
    actor: i64,
    book: i64,
    ids: &[i64],
    change: BulkScheduleChange,
    lock: bool,
) -> Result<Vec<ReviewedSchedule>, AuthorError> {
    let move_deadline = matches!(change, BulkScheduleChange::Move { .. });
    if lock {
        let locked: Vec<i64> = sqlx::query_scalar(
            "SELECT chapter_id FROM chapter_scheduled_releases
             WHERE book_id=$1 AND owner_user_id=$2 AND chapter_id=ANY($3) AND status='pending'
             ORDER BY chapter_id FOR UPDATE",
        )
        .bind(book)
        .bind(actor)
        .bind(ids)
        .fetch_all(&mut **tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if locked.len() != ids.len() {
            return Err(AuthorError::Conflict);
        }
    }
    let rows = sqlx::query(
        "SELECT c.id,c.chapter_no,s.version_id,s.expected_revision,s.claim_generation,
                EXTRACT(EPOCH FROM s.scheduled_at)::bigint AS scheduled_epoch,
                (EXTRACT(EPOCH FROM s.updated_at)*1000000)::bigint AS updated_epoch_us
         FROM chapter_scheduled_releases s
         JOIN chapters c ON c.id=s.chapter_id AND c.book_id=s.book_id
         JOIN books b ON b.id=s.book_id
         WHERE s.book_id=$1 AND s.owner_user_id=$2 AND s.chapter_id=ANY($3)
           AND s.status='pending' AND c.visibility='draft' AND NOT c.is_deleted
           AND c.author_draft_archived_at IS NULL
           AND (NOT $4 OR (
                b.visibility='public' AND b.visibility_status='active'
                AND c.access_level='free' AND c.price_amount=0
                AND NOT c.admin_hold AND c.edit_revision=s.expected_revision
                AND EXISTS (SELECT 1 FROM chapter_working_drafts d
                    WHERE d.chapter_id=c.id AND d.version_id=s.version_id)
           ))
         ORDER BY c.id",
    )
    .bind(book)
    .bind(actor)
    .bind(ids)
    .bind(move_deadline)
    .fetch_all(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    if rows.len() != ids.len() {
        return Err(AuthorError::Conflict);
    }
    rows.into_iter()
        .map(|row| {
            Ok(ReviewedSchedule {
                chapter_id: row.try_get("id")?,
                chapter_no: row.try_get("chapter_no")?,
                version_id: row.try_get("version_id")?,
                edit_revision: row.try_get("expected_revision")?,
                scheduled_epoch: row.try_get("scheduled_epoch")?,
                claim_generation: row.try_get("claim_generation")?,
                updated_epoch_us: row.try_get("updated_epoch_us")?,
            })
        })
        .collect::<Result<Vec<_>, sqlx::Error>>()
        .map_err(|_| AuthorError::Unavailable)
}

async fn parse_new_deadline(
    tx: &mut Transaction<'_, Postgres>,
    utc: &str,
) -> Result<i64, AuthorError> {
    if utc.len() != 16
        || !utc.bytes().enumerate().all(|(index, byte)| match index {
            4 | 7 => byte == b'-',
            10 => byte == b'T',
            13 => byte == b':',
            _ => byte.is_ascii_digit(),
        })
    {
        return Err(AuthorError::Invalid);
    }
    let epoch =
        sqlx::query_scalar("SELECT EXTRACT(EPOCH FROM ($1::timestamp AT TIME ZONE 'UTC'))::bigint")
            .bind(utc)
            .fetch_one(&mut **tx)
            .await
            .map_err(|_| AuthorError::Invalid)?;
    validate_deadline(tx, epoch).await?;
    Ok(epoch)
}

impl PgAuthoring {
    /// Pass a new UTC deadline to move the group. No deadline means cancellation.
    /// The preview does not lock rows against the release worker.
    pub async fn preview_bulk_schedule_change(
        &self,
        actor: i64,
        book: i64,
        numbers: &[i32],
        new_utc: Option<&str>,
    ) -> Result<BulkScheduleChangePreview, AuthorError> {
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
        let change = match new_utc {
            None => BulkScheduleChange::Cancel,
            Some(utc) => BulkScheduleChange::Move {
                deadline_epoch: parse_new_deadline(&mut tx, utc).await?,
            },
        };
        let ids = ids_by_number(&mut tx, book, numbers).await?;
        let schedules = scheduled_selection(&mut tx, actor, book, &ids, change, false).await?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(BulkScheduleChangePreview {
            book_id: book,
            change,
            schedules,
        })
    }

    /// The worker can claim before this lock or skip the locked row, but it
    /// cannot claim a confirmed cancellation or the old deadline after commit.
    pub async fn apply_bulk_schedule_change(
        &self,
        actor: i64,
        digest: &[u8; 32],
        expected: BulkScheduleChangePreview,
    ) -> Result<u64, AuthorError> {
        let book = expected.book_id;
        let ids: Vec<_> = expected
            .schedules
            .iter()
            .map(|row| row.chapter_id)
            .collect();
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
        let current =
            scheduled_selection(&mut tx, actor, book, &ids, expected.change, true).await?;
        if expected.schedules != current {
            return Err(AuthorError::Conflict);
        }
        let deadline = match expected.change {
            BulkScheduleChange::Cancel => None,
            BulkScheduleChange::Move { deadline_epoch } => {
                validate_deadline(&mut tx, deadline_epoch).await?;
                Some(deadline_epoch)
            }
        };
        let count = sqlx::query(
            "UPDATE chapter_scheduled_releases
             SET scheduled_at=COALESCE(to_timestamp($4::double precision),scheduled_at),
                 status=CASE WHEN $4::double precision IS NULL THEN 'cancelled' ELSE 'pending' END,
                 updated_at=clock_timestamp()
             WHERE book_id=$1 AND owner_user_id=$2 AND chapter_id=ANY($3) AND status='pending'",
        )
        .bind(book)
        .bind(actor)
        .bind(&ids[..])
        .bind(deadline)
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
