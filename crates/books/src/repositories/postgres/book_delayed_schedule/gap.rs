//! Moving a waiting chapter changes the relative spacing of the same queue.
use super::super::book_display_order::owner_revision;
use super::{
    announcement::{ready_announcements, DelayedPreviewPolicy},
    load_schedule, lock_session,
    preview::{forecast_cursor, offset_slot},
    PgAuthoring,
};
use crate::services::{authoring::AuthorError, book_delayed_schedule::parse_publication_times};

/// First slot at or after the requested local date and time, never before
/// the cursor or the previous chapter. Duplicate minutes retain their order.
fn requested_offset(
    day: i32,
    minute: i32,
    interval: i32,
    cursor: i32,
    minutes: &[i32],
    earliest: i64,
) -> Option<i64> {
    if interval < 1 || minutes.is_empty() || day > 365_000 || !(0..1440).contains(&minute) {
        return None;
    }
    let count = i64::try_from(minutes.len()).ok()?;
    let days = i64::from(day.max(0));
    let interval = i64::from(interval);
    let mut cycle = days / interval;
    let index = if day < 0 {
        0
    } else if days % interval != 0 {
        cycle += 1;
        0
    } else if let Some(index) = minutes.iter().position(|value| *value >= minute) {
        i64::try_from(index).ok()?
    } else {
        cycle += 1;
        0
    };
    let offset = cycle.checked_mul(count)?.checked_add(index)? - i64::from(cursor);
    Some(offset.max(earliest))
}

fn valid_local_input(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 16
        && bytes.iter().enumerate().all(|(index, byte)| match index {
            4 | 7 => *byte == b'-',
            10 => *byte == b'T',
            13 => *byte == b':',
            _ => byte.is_ascii_digit(),
        })
}

impl PgAuthoring {
    /// Resolve the requested time to the next valid cadence slot. The
    /// preceding chapters keep their positions. The suffix moves with this
    /// one gap, and a manual release still consumes no slot. Owner only.
    pub async fn move_delayed_queue_chapter(
        &self,
        actor: i64,
        digest: &[u8; 32],
        book: i64,
        number: i32,
        expected_revision: i64,
        local_target: &str,
    ) -> Result<(), AuthorError> {
        if number <= 0 || expected_revision < 0 || !valid_local_input(local_target) {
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
            "SELECT visibility='public' AND visibility_status='active'
             FROM books WHERE id=$1",
        )
        .bind(book)
        .fetch_one(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        let (schedule, _) = load_schedule(&mut tx, book).await?;
        if !active || !schedule.enabled || schedule.schedule_revision != expected_revision {
            return Err(AuthorError::Conflict);
        }
        let private = DelayedPreviewPolicy {
            mode: "all".into(),
            count: 1,
            show_dates: true,
            revision: 0,
        };
        let rows = ready_announcements(&mut tx, book, &private, 0, Some(&[number])).await?;
        let row = rows
            .first()
            .filter(|row| row.3)
            .ok_or(AuthorError::Conflict)?;
        let (target, cursor) = forecast_cursor(&mut tx, book, &schedule).await?;
        let minutes = parse_publication_times(&schedule.publication_times)?;
        // Validate the calendar value before any timestamp cast. Use the
        // actual Moscow date of the effective cursor, not the UTC date.
        let requested: Option<(i32, i32)> = sqlx::query_as(
            "WITH input AS (
                SELECT CASE WHEN pg_input_is_valid($2::text,'timestamp without time zone')
                            THEN $2::text::timestamp END AS local_time
             )
             SELECT local_time::date-
                       ($1::text::timestamptz AT TIME ZONE 'Europe/Moscow')::date,
                    extract(hour FROM local_time)::integer*60+
                       extract(minute FROM local_time)::integer
             FROM input
             WHERE local_time IS NOT NULL AND isfinite(local_time)
               AND local_time >= date_trunc('minute',clock_timestamp() AT TIME ZONE 'Europe/Moscow')",
        )
        .bind(&target)
        .bind(local_target)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| AuthorError::Invalid)?;
        let (day, minute) = requested.ok_or(AuthorError::Invalid)?;
        let current_offset = row.2 - 1;
        let earliest = current_offset - i64::from(row.4);
        let same = offset_slot(
            cursor,
            current_offset,
            schedule.interval_days,
            minutes.len(),
        )
        .is_some_and(|(days, index)| days == day && minutes[index] == minute);
        let desired = if same {
            current_offset
        } else {
            requested_offset(
                day,
                minute,
                schedule.interval_days,
                cursor,
                &minutes,
                earliest,
            )
            .ok_or(AuthorError::Invalid)?
        };
        // Apply the same range guard as the public and owner projections.
        offset_slot(cursor, desired, schedule.interval_days, minutes.len())
            .ok_or(AuthorError::Invalid)?;
        let gap = i32::try_from(desired - earliest).map_err(|_| AuthorError::Invalid)?;
        if !(0..=36_500_000).contains(&gap) {
            return Err(AuthorError::Invalid);
        }
        if gap == row.4 {
            tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
            return Ok(());
        }
        let changed = sqlx::query(
            "UPDATE chapters SET author_delayed_gap_slots=$3
             WHERE book_id=$1 AND chapter_no=$2 AND visibility='draft'
               AND NOT is_deleted AND NOT admin_hold AND author_draft_archived_at IS NULL",
        )
        .bind(book)
        .bind(number)
        .bind(gap)
        .execute(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if changed.rows_affected() != 1 {
            return Err(AuthorError::Conflict);
        }
        // Fence any older bound occurrence using the existing revision.
        // Do not change the first available slot, unless downtime already
        // moved its read-only forecast to a new effective cursor.
        let updated = sqlx::query(
            "UPDATE book_delayed_publication_settings
             SET schedule_revision=schedule_revision+1,next_slot_at=$2::text::timestamptz,
                 next_slot_index=$3,updated_at=clock_timestamp(),updated_by=$4
             WHERE book_id=$1 AND enabled AND schedule_revision=$5",
        )
        .bind(book)
        .bind(target)
        .bind(cursor)
        .bind(actor)
        .bind(expected_revision)
        .execute(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if updated.rows_affected() != 1 {
            return Err(AuthorError::Conflict);
        }
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{requested_offset, valid_local_input};

    #[test]
    fn shift_rounds_to_cadence_and_never_overtakes_predecessor() {
        let minutes = [540, 540, 1080];
        assert_eq!(requested_offset(0, 540, 2, 0, &minutes, 1), Some(1));
        assert_eq!(requested_offset(0, 600, 2, 0, &minutes, 1), Some(2));
        assert_eq!(requested_offset(1, 0, 2, 0, &minutes, 1), Some(3));
        assert_eq!(requested_offset(2, 540, 2, 1, &minutes, 0), Some(2));
        assert_eq!(requested_offset(-1, 0, 2, 1, &minutes, 2), Some(2));
        assert_eq!(requested_offset(0, 1100, 2, 0, &minutes, 0), Some(3));
        assert!(valid_local_input("2027-01-03T09:00"));
        assert!(!valid_local_input("2027-01-03 09:00"));
        assert!(!valid_local_input("2027-01-03T09:00Z"));
    }
}
