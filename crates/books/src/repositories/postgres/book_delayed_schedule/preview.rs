//! S058: read-only projection of the existing cadence; no chapter timers.
use super::{load_schedule, occurrences::missed_cursor_target, require_manager, PgAuthoring};
use crate::services::{
    authoring::AuthorError,
    book_delayed_schedule::{parse_publication_times, BookDelayedSchedule},
};
use sqlx::{Postgres, Transaction};

// The single-book preview and list projection deliberately share this
// frontier predicate. Only the list may count waiting drafts of an inactive book.
macro_rules! queue_facts_sql {
    ($visibility:literal) => {
        concat!(
            "WITH candidates AS (
                SELECT c.visibility,c.admin_hold,c.id,c.author_delayed_gap_slots AS gap,
                       COALESCE(c.display_order_key,c.chapter_no::bigint*4294967296) AS order_key,
                       COALESCE(c.reader_released_at>statement_timestamp(),false) AS future_gate,
                       EXISTS(SELECT 1 FROM chapter_scheduled_releases s
                              WHERE s.chapter_id=c.id AND s.status IN ('pending','claimed')) AS legacy
                FROM chapters c
                LEFT JOIN chapter_publications p ON p.chapter_id=c.id
                WHERE c.book_id=b.id",
            $visibility,
            "
                  AND NOT c.is_deleted AND c.author_draft_archived_at IS NULL
                  AND NOT c.author_registration_release_pending
                  AND NOT (c.visibility='public' AND p.version_id IS NOT NULL
                           AND NOT c.admin_hold
                           AND (c.reader_released_at IS NULL
                                OR c.reader_released_at<=statement_timestamp()))
             )
             SELECT count(*) FILTER (WHERE visibility='draft') AS waiting,
                    (SELECT count(*) FROM chapter_scheduled_releases
                     WHERE book_id=b.id AND status IN ('pending','claimed')) AS legacy,
                    COALESCE(bool_or(visibility<>'draft' OR admin_hold OR future_gate OR legacy),false)
                    OR EXISTS (
                        SELECT 1 FROM book_delayed_publication_settings s
                        JOIN book_delayed_publication_occurrences o ON o.book_id=s.book_id
                          AND o.schedule_revision=s.schedule_revision
                          AND o.target_at=s.next_slot_at AND o.slot_index=s.next_slot_index
                        WHERE s.book_id=b.id AND s.enabled AND o.status='blocked'
                    ) AS blocked,
                    COALESCE((SELECT gap FROM candidates ORDER BY order_key,id LIMIT 1),0) AS first_gap,
                    COALESCE(sum(gap),0) AS total_gap
             FROM candidates"
        )
    };
}
pub(super) use queue_facts_sql;

#[derive(Debug, PartialEq, Eq)]
pub struct QueuePreview {
    pub schedule: BookDelayedSchedule,
    pub waiting: i64,
    pub legacy_schedules: i64,
    pub blocked: bool,
    pub next_moscow: Option<String>,
    pub last_moscow: Option<String>,
    pub reserve_days: Option<i64>,
}

// Relative position from the actual cursor, including duplicate slot times.
// Dates are calculated from the Moscow calendar, not UTC day arithmetic.
pub(super) fn offset_slot(
    cursor: i32,
    position: i64,
    interval: i32,
    slots: usize,
) -> Option<(i32, usize)> {
    let count = i64::try_from(slots).ok()?;
    if count == 0 || cursor < 0 || i64::from(cursor) >= count || position < 0 || interval < 1 {
        return None;
    }
    let index = i64::from(cursor).checked_add(position)?;
    let days = (index / count).checked_mul(i64::from(interval))?;
    // Avoid timestamp/date overflow for extreme multi-century forecasts.
    if days > 365_000 {
        return None;
    }
    Some((
        i32::try_from(days).ok()?,
        usize::try_from(index % count).ok()?,
    ))
}

pub(super) async fn forecast_cursor(
    tx: &mut Transaction<'_, Postgres>,
    book: i64,
    schedule: &BookDelayedSchedule,
) -> Result<(String, i32), AuthorError> {
    if let Some(recovered) = missed_cursor_target(tx, book).await? {
        return Ok(recovered);
    }
    Ok((
        schedule
            .next_slot_utc
            .clone()
            .ok_or(AuthorError::Unavailable)?,
        schedule.next_slot_index.ok_or(AuthorError::Unavailable)?,
    ))
}

async fn forecast(
    tx: &mut Transaction<'_, Postgres>,
    book: i64,
    preview: &mut QueuePreview,
    first_gap: i32,
    total_gap: i64,
) -> Result<(), AuthorError> {
    if !preview.schedule.enabled || preview.waiting == 0 || preview.blocked {
        return Ok(());
    }
    let (target, cursor) = forecast_cursor(tx, book, &preview.schedule).await?;
    let minutes = parse_publication_times(&preview.schedule.publication_times)?;
    let Some((first_days, first_index)) = offset_slot(
        cursor,
        i64::from(first_gap),
        preview.schedule.interval_days,
        minutes.len(),
    ) else {
        return Ok(());
    };
    let Some((days, index)) = offset_slot(
        cursor,
        preview.waiting - 1 + total_gap,
        preview.schedule.interval_days,
        minutes.len(),
    ) else {
        return Ok(());
    };
    let last_minute = minutes[index];
    let (next, last, reserve): (String, String, i64) = sqlx::query_as(
        "WITH cursor AS (
            SELECT $1::text::timestamptz AT TIME ZONE 'Europe/Moscow' AS local_time
         ), dates AS (
            SELECT local_time,
                   (local_time::date+$4::integer)::timestamp
                        +make_interval(mins=>$5::integer) AS first_time,
                   (local_time::date+$2::integer)::timestamp
                        +make_interval(mins=>$3::integer) AS last_time
            FROM cursor
         )
         SELECT to_char(first_time,'DD.MM.YYYY HH24:MI'),
                to_char(last_time,'DD.MM.YYYY HH24:MI'),
                GREATEST(0,last_time::date-
                   (statement_timestamp() AT TIME ZONE 'Europe/Moscow')::date)::bigint
         FROM dates",
    )
    .bind(target)
    .bind(days)
    .bind(last_minute)
    .bind(first_days)
    .bind(minutes[first_index])
    .fetch_one(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    preview.next_moscow = Some(next);
    preview.last_moscow = Some(last);
    preview.reserve_days = Some(reserve);
    Ok(())
}

impl PgAuthoring {
    /// Manager-only forecast. Keep ambiguous legacy rows private. A held
    /// public chapter, future reader gate, individual timer or blocked slot
    /// is an unresolved frontier, not a promise of the next release date.
    pub async fn book_queue_preview(
        &self,
        actor: i64,
        book: i64,
    ) -> Result<QueuePreview, AuthorError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        require_manager(&mut tx, actor, book, false).await?;
        let (schedule, _) = load_schedule(&mut tx, book).await?;
        let (waiting, legacy, blocked, first_gap, total_gap): (i64, i64, bool, i32, i64) =
            sqlx::query_as(concat!(
                "SELECT facts.waiting,facts.legacy,facts.blocked,facts.first_gap,facts.total_gap
                 FROM books b CROSS JOIN LATERAL (",
                queue_facts_sql!(
                    " AND b.visibility='public' AND b.visibility_status='active'
                  AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')"
                ),
                ") facts WHERE b.id=$1"
            ))
            .bind(book)
            .fetch_one(&mut *tx)
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        let mut preview = QueuePreview {
            schedule,
            waiting,
            legacy_schedules: legacy,
            blocked,
            next_moscow: None,
            last_moscow: None,
            reserve_days: None,
        };
        forecast(&mut tx, book, &mut preview, first_gap, total_gap).await?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(preview)
    }
}

#[cfg(test)]
mod tests {
    use super::offset_slot;

    #[test]
    fn cursor_offset_preserves_duplicate_slots_and_cadence() {
        assert_eq!(offset_slot(0, 0, 2, 3), Some((0, 0)));
        assert_eq!(offset_slot(0, 1, 2, 3), Some((0, 1)));
        assert_eq!(offset_slot(1, 1, 2, 3), Some((0, 2)));
        assert_eq!(offset_slot(1, 2, 2, 3), Some((2, 0)));
        assert_eq!(offset_slot(1, 5, 2, 3), Some((4, 0)));
        assert_eq!(offset_slot(3, 0, 2, 3), None);
        assert_eq!(offset_slot(0, 0, 2, 0), None);
        assert_eq!(offset_slot(0, i64::MAX, 3650, 1), None);
    }
}
