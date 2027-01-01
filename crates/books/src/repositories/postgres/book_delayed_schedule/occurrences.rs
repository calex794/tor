//! NEwBOO S058: persisted slot identity, lease and revision fence.
//! No chapter binding, publication or worker activation in this layer.
use super::super::PgAuthoring;
use crate::services::authoring::{valid_command_key, AuthorError};
use sqlx::{Postgres, Row, Transaction};

const MAX_MISSED_CURSORS_PER_CLAIM: usize = 16;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BookSlotClaim {
    pub book_id: i64,
    pub schedule_revision: i64,
    pub local_date: String,
    pub slot_index: i32,
    pub target_utc: String,
    pub attempt_count: i32,
}

enum ClaimAttempt {
    SkippedMissedCursor,
    Done(Option<BookSlotClaim>),
}

/// Read-only recovery target shared with the author forecast. Only an
/// unstarted missed slot is skipped; an existing occurrence stays pinned.
pub(super) async fn missed_cursor_target(
    tx: &mut Transaction<'_, Postgres>,
    book: i64,
) -> Result<Option<(String, i32)>, AuthorError> {
    let overdue: Option<(i32, i32, i32)> = sqlx::query_as(
        "SELECT (s.anchor_date - DATE '1970-01-01')::integer,
                ((statement_timestamp() AT TIME ZONE 'Europe/Moscow')::date
                    - DATE '1970-01-01')::integer,
                s.interval_days
         FROM book_delayed_publication_settings s
         WHERE s.book_id=$1 AND s.enabled
           AND s.next_slot_at<statement_timestamp()-interval '15 minutes'
           AND NOT EXISTS (
               SELECT 1 FROM book_delayed_publication_occurrences o
               WHERE o.book_id=s.book_id
                 AND o.schedule_revision=s.schedule_revision
                 AND o.target_at=s.next_slot_at AND o.slot_index=s.next_slot_index
           )",
    )
    .bind(book)
    .fetch_optional(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    let Some((anchor, today, interval)) = overdue else {
        return Ok(None);
    };
    let minutes: Vec<i32> = sqlx::query_scalar(
        "SELECT minute_of_day FROM book_delayed_publication_slots
         WHERE book_id=$1 ORDER BY slot_index LIMIT 101",
    )
    .bind(book)
    .fetch_all(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    let day = super::on_cadence_day(anchor, today, interval)?;
    Ok(Some(super::next_slot(tx, day, interval, &minutes).await?))
}

/// The worker holds Book -> settings locks throughout recovery.
async fn skip_unstarted_missed_cursor(
    tx: &mut Transaction<'_, Postgres>,
    book: i64,
) -> Result<bool, AuthorError> {
    let Some((target, index)) = missed_cursor_target(tx, book).await? else {
        return Ok(false);
    };
    let changed = sqlx::query(
        "UPDATE book_delayed_publication_settings
         SET next_slot_at=$2::text::timestamptz,next_slot_index=$3
         WHERE book_id=$1 AND enabled",
    )
    .bind(book)
    .bind(target)
    .bind(index)
    .execute(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?
    .rows_affected();
    if changed != 1 {
        return Err(AuthorError::Conflict);
    }
    Ok(true)
}

impl PgAuthoring {
    /// Claim exactly one due schedule. Book is locked before the settings row,
    /// matching the author-settings lock order and avoiding transfer deadlocks.
    /// In-flight, blocked and terminal occurrences are never hot-looped.
    pub async fn claim_due_book_slot(
        &self,
        token: &str,
    ) -> Result<Option<BookSlotClaim>, AuthorError> {
        self.claim_due_book_slot_scoped(token, true).await
    }

    /// The runtime may process free cadence while paid delivery is stopped.
    /// Filter the exact first invisible chapter, not an arbitrary later free
    /// chapter. A paid frontier stays pending, with no terminal state change.
    pub async fn claim_due_book_slot_scoped(
        &self,
        token: &str,
        allow_paid: bool,
    ) -> Result<Option<BookSlotClaim>, AuthorError> {
        self.claim_due_book_slot_scoped_with_jitter(token, allow_paid, false)
            .await
    }

    /// Admission uses the indexed dispatch timestamp when jitter is enabled.
    /// The nominal cursor and occurrence identity remain unchanged.
    pub async fn claim_due_book_slot_scoped_with_jitter(
        &self,
        token: &str,
        allow_paid: bool,
        jitter: bool,
    ) -> Result<Option<BookSlotClaim>, AuthorError> {
        if !valid_command_key(token) {
            return Err(AuthorError::Invalid);
        }
        // A bounded scan lets another due Book proceed even when the first
        // Book's unstarted cursor has been advanced after downtime.
        for _ in 0..MAX_MISSED_CURSORS_PER_CLAIM {
            match self
                .try_claim_due_book_slot(token, allow_paid, jitter)
                .await?
            {
                ClaimAttempt::SkippedMissedCursor => continue,
                ClaimAttempt::Done(claim) => return Ok(claim),
            }
        }
        Ok(None)
    }

    async fn try_claim_due_book_slot(
        &self,
        token: &str,
        allow_paid: bool,
        jitter: bool,
    ) -> Result<ClaimAttempt, AuthorError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        // Both query variants are compile-time literals; keep their indexed bounds.
        macro_rules! select_sql {
            ($column:literal) => {
                concat!(
                    "SELECT b.id FROM books b
             JOIN book_delayed_publication_settings s ON s.book_id=b.id
             WHERE s.enabled AND s.",
                    $column,
                    "<=statement_timestamp()
               AND NOT b.admin_hold AND NOT b.is_deleted
               AND b.visibility='public' AND b.visibility_status='active'
               AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
               AND ($1 OR COALESCE((
                   SELECT c.access_level<>'paid' FROM chapters c
                   LEFT JOIN chapter_publications p ON p.chapter_id=c.id",
                    first_waiting!("b.id"),
                    "),TRUE))
               AND NOT EXISTS (
                   SELECT 1 FROM book_delayed_publication_occurrences o
                   WHERE o.book_id=s.book_id
                     AND o.schedule_revision=s.schedule_revision
                     AND o.target_at=s.next_slot_at
                     AND o.slot_index=s.next_slot_index
                     AND (o.status IN ('completed','empty','blocked','cancelled')
                       OR (o.status='processing'
                           AND o.processing_lease_expires_at>clock_timestamp()))
               )
             ORDER BY s.",
                    $column,
                    ",b.id
             FOR UPDATE OF b SKIP LOCKED LIMIT 1",
                )
            };
        }
        let select = if jitter {
            select_sql!("dispatch_at")
        } else {
            select_sql!("next_slot_at")
        };
        let book: Option<i64> = sqlx::query_scalar(select)
            .bind(allow_paid)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        let Some(book) = book else {
            return Ok(ClaimAttempt::Done(None));
        };
        macro_rules! select_active_sql {
            ($column:literal) => {
                concat!(
                    "SELECT book_id FROM book_delayed_publication_settings
             WHERE book_id=$1 AND enabled AND ",
                    $column,
                    "<=statement_timestamp()
             FOR UPDATE",
                )
            };
        }
        let select_active = if jitter {
            select_active_sql!("dispatch_at")
        } else {
            select_active_sql!("next_slot_at")
        };
        let active: Option<i64> = sqlx::query_scalar(select_active)
            .bind(book)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        if active.is_none() {
            return Ok(ClaimAttempt::Done(None));
        }
        // Allow normal dispatch jitter and short worker delays. After a
        // prolonged outage, skip unstarted past slots, not chapter order.
        if skip_unstarted_missed_cursor(&mut tx, book).await? {
            tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
            return Ok(ClaimAttempt::SkippedMissedCursor);
        }
        // Cursor identity is generated from the settings row under its lock.
        // Retrying the same cursor may never create a second occurrence.
        sqlx::query(
            "INSERT INTO book_delayed_publication_occurrences
                 (book_id,schedule_revision,local_date,slot_index,target_at)
             SELECT book_id,schedule_revision,
                    (next_slot_at AT TIME ZONE 'Europe/Moscow')::date,
                    next_slot_index,next_slot_at
             FROM book_delayed_publication_settings WHERE book_id=$1
             ON CONFLICT DO NOTHING",
        )
        .bind(book)
        .execute(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        macro_rules! claim_sql_sql {
            ($column:literal) => {
                concat!(
                    r#"UPDATE book_delayed_publication_occurrences o
               SET status='processing',
                   attempt_count=o.attempt_count+1,
                   processing_token=$2,
                   processing_lease_expires_at=clock_timestamp()+interval '5 minutes',
                   started_at=COALESCE(o.started_at,clock_timestamp()),
                   last_error_code=NULL
               FROM book_delayed_publication_settings s
               WHERE s.book_id=$1 AND o.book_id=s.book_id
                 AND o.schedule_revision=s.schedule_revision
                 AND o.target_at=s.next_slot_at
                 AND o.slot_index=s.next_slot_index
                 AND s.enabled AND s."#,
                    $column,
                    r#"<=statement_timestamp()
                 AND (o.status='pending'
                      OR (o.status='processing' AND
                          o.processing_lease_expires_at<=clock_timestamp()))
               RETURNING o.book_id,o.schedule_revision,o.slot_index,
                         to_char(o.local_date,'YYYY-MM-DD') AS local_date,
                         to_char(o.target_at AT TIME ZONE 'UTC',
                                'YYYY-MM-DD"T"HH24:MI:SS.US"Z"') AS target_utc,
                         o.attempt_count"#,
                )
            };
        }
        let claim_sql = if jitter {
            claim_sql_sql!("dispatch_at")
        } else {
            claim_sql_sql!("next_slot_at")
        };
        let row = sqlx::query(claim_sql)
            .bind(book)
            .bind(token)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        let claim = row
            .map(|row| {
                Ok(BookSlotClaim {
                    book_id: row
                        .try_get("book_id")
                        .map_err(|_| AuthorError::Unavailable)?,
                    schedule_revision: row
                        .try_get("schedule_revision")
                        .map_err(|_| AuthorError::Unavailable)?,
                    local_date: row
                        .try_get("local_date")
                        .map_err(|_| AuthorError::Unavailable)?,
                    slot_index: row
                        .try_get("slot_index")
                        .map_err(|_| AuthorError::Unavailable)?,
                    target_utc: row
                        .try_get("target_utc")
                        .map_err(|_| AuthorError::Unavailable)?,
                    attempt_count: row
                        .try_get("attempt_count")
                        .map_err(|_| AuthorError::Unavailable)?,
                })
            })
            .transpose()?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(ClaimAttempt::Done(claim))
    }

    /// Read-only diagnostic for an exact token, lease and schedule cursor.
    /// This result must NOT authorize a later release by itself: any future
    /// publication must recheck the fence under the Book transaction lock.
    pub async fn book_slot_claim_is_current(
        &self,
        claim: &BookSlotClaim,
        token: &str,
    ) -> Result<bool, AuthorError> {
        if !valid_command_key(token) || claim.book_id <= 0 || claim.schedule_revision <= 0 {
            return Err(AuthorError::Invalid);
        }
        let current: bool = sqlx::query_scalar(
            "SELECT EXISTS(
                SELECT 1 FROM book_delayed_publication_occurrences o
                JOIN book_delayed_publication_settings s ON s.book_id=o.book_id
                JOIN books b ON b.id=o.book_id
                WHERE o.book_id=$1 AND o.schedule_revision=$2
                  AND o.local_date=$3::date AND o.slot_index=$4
                  AND o.target_at=$5::timestamptz
                  AND o.status='processing' AND o.processing_token=$6
                  AND o.processing_lease_expires_at>clock_timestamp()
                  AND s.enabled AND s.schedule_revision=o.schedule_revision
                  AND s.next_slot_at=o.target_at AND s.next_slot_index=o.slot_index
                  AND NOT b.admin_hold AND NOT b.is_deleted
                  AND b.visibility='public' AND b.visibility_status='active'
                  AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
            )",
        )
        .bind(claim.book_id)
        .bind(claim.schedule_revision)
        .bind(&claim.local_date)
        .bind(claim.slot_index)
        .bind(&claim.target_utc)
        .bind(token)
        .fetch_one(&self.pool)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        Ok(current)
    }
}
