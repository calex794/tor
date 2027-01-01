//! S058: opt-in, metadata-only announcements. No reader or purchase authority.
use super::super::book_display_order::owner_revision;
use super::{
    load_schedule, lock_session,
    preview::{forecast_cursor, offset_slot},
    PgAuthoring,
};
use crate::services::{authoring::AuthorError, book_delayed_schedule::parse_publication_times};
use serde::Serialize;
use sqlx::{Postgres, Transaction};
use std::collections::BTreeMap;

const PAGE_SIZE: usize = 100;

#[derive(Clone, Debug, PartialEq, Eq, sqlx::FromRow)]
pub struct DelayedPreviewPolicy {
    pub mode: String,
    pub count: i32,
    pub show_dates: bool,
    pub revision: i64,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct PublicDelayedChapter {
    pub number: i32,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release_moscow: Option<String>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct PublicDelayedPage {
    pub chapters: Vec<PublicDelayedChapter>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_offset: Option<i64>,
}

async fn policy(
    tx: &mut Transaction<'_, Postgres>,
    book: i64,
) -> Result<DelayedPreviewPolicy, AuthorError> {
    sqlx::query_as(
        "SELECT delayed_preview_mode AS mode,delayed_preview_count AS count,
                delayed_preview_show_dates AS show_dates,delayed_preview_revision AS revision
         FROM books WHERE id=$1",
    )
    .bind(book)
    .fetch_one(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)
}

impl PgAuthoring {
    pub async fn owned_delayed_preview_policy(
        &self,
        actor: i64,
        book: i64,
    ) -> Result<DelayedPreviewPolicy, AuthorError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        owner_revision(&mut tx, actor, book, false).await?;
        let current = policy(&mut tx, book).await?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(current)
    }

    pub async fn replace_delayed_preview_policy(
        &self,
        actor: i64,
        digest: &[u8; 32],
        book: i64,
        requested: &DelayedPreviewPolicy,
    ) -> Result<DelayedPreviewPolicy, AuthorError> {
        if !matches!(requested.mode.as_str(), "hidden" | "next" | "all")
            || !(1..=10_000).contains(&requested.count)
            || requested.revision < 0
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
        owner_revision(&mut tx, actor, book, true).await?;
        let current = policy(&mut tx, book).await?;
        if current == *requested {
            tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
            return Ok(current);
        }
        if current.revision != requested.revision {
            return Err(AuthorError::Conflict);
        }
        sqlx::query(
            "UPDATE books SET delayed_preview_mode=$2,delayed_preview_count=$3,
                delayed_preview_show_dates=$4,delayed_preview_revision=delayed_preview_revision+1
             WHERE id=$1",
        )
        .bind(book)
        .bind(&requested.mode)
        .bind(requested.count)
        .bind(requested.show_dates)
        .execute(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        let saved = policy(&mut tx, book).await?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(saved)
    }

    /// The public reader gate is repeated here, rather than trusting an
    /// earlier HTML render or a supplied book ID. One snapshot pins policy,
    /// canonical queue, readiness and cadence. Titles only; no chapter IDs,
    /// bodies, offers, purchase links or object locations leave this query.
    pub async fn public_delayed_preview(
        &self,
        book: i64,
        digest: Option<&[u8; 32]>,
        offset: i64,
    ) -> Result<Option<PublicDelayedPage>, AuthorError> {
        if book <= 0 || !(0..=1_000_000).contains(&offset) {
            return Err(AuthorError::Invalid);
        }
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
            .execute(&mut *tx)
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        let selected: Option<DelayedPreviewPolicy> = sqlx::query_as(
            "SELECT b.delayed_preview_mode AS mode,b.delayed_preview_count AS count,
                    b.delayed_preview_show_dates AS show_dates,b.delayed_preview_revision AS revision
             FROM books b WHERE b.id=$1 AND b.visibility='public' AND b.visibility_status='active'
               AND NOT b.admin_hold AND NOT b.is_deleted
               AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
               AND b.delayed_preview_mode<>'hidden'
               AND (b.access_level='basic' OR EXISTS (
                   SELECT 1 FROM sessions sess JOIN users acct ON acct.id=sess.user_id
                   WHERE sess.token_hash=$2::bytea AND sess.revoked_at IS NULL
                     AND sess.expires_at>now() AND acct.account_state='active'
                     AND ((b.access_level='adult' AND acct.adult_enabled)
                       OR (b.access_level='pro_adult' AND EXISTS (
                          SELECT 1 FROM user_level_grants ag WHERE ag.user_id=acct.id
                            AND ag.level='pro_adult' AND ag.is_active)))
               ))",
        )
        .bind(book)
        .bind(digest.map(|value| value.as_slice()))
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        let Some(selected) = selected else {
            return Ok(None);
        };
        let mut rows = ready_announcements(&mut tx, book, &selected, offset, None).await?;
        let more = rows.len() > PAGE_SIZE;
        rows.truncate(PAGE_SIZE);
        let dates = announcement_dates(&mut tx, book, &selected, &rows).await?;
        let chapters = rows
            .into_iter()
            .zip(dates)
            .map(
                |((number, title, _, _, _), release_moscow)| PublicDelayedChapter {
                    number,
                    title,
                    release_moscow,
                },
            )
            .collect();
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(Some(PublicDelayedPage {
            chapters,
            next_offset: more.then_some(offset + PAGE_SIZE as i64),
        }))
    }
}

pub(super) type AnnouncedRow = (i32, String, i64, bool, i32);

pub(super) async fn ready_announcements(
    tx: &mut Transaction<'_, Postgres>,
    book: i64,
    selected: &DelayedPreviewPolicy,
    offset: i64,
    numbers: Option<&[i32]>,
) -> Result<Vec<AnnouncedRow>, AuthorError> {
    // Rank before eligibility filtering: a hidden/unprepared earlier chapter
    // must not allow the N-window to leak later titles. A saved working pointer
    // or a verified staged paid edition is required. Archived rows and older
    // independent schedules do not become public announcements.
    sqlx::query_as(concat!(
        "WITH candidates AS (
           SELECT c.chapter_no,c.title,
                  c.author_delayed_gap_slots AS gap,
                  row_number() OVER queue_order AS position,
                  sum(c.author_delayed_gap_slots) OVER queue_order AS cumulative_gap,
                  (c.visibility='draft' AND NOT c.admin_hold
                    AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
                    AND NOT EXISTS (SELECT 1 FROM chapter_scheduled_releases s
                        WHERE s.chapter_id=c.id AND s.status IN ('pending','claimed'))
                    AND (CASE WHEN c.author_republication_pending THEN ",
        retained_ready!(),
        " WHEN p.version_id IS NOT NULL THEN false
                       WHEN c.access_level='free' AND c.price_amount=0 THEN EXISTS (
                         SELECT 1 FROM chapter_versions v WHERE v.chapter_id=c.id AND v.id=d.version_id
                       )
                       WHEN c.access_level='paid' AND c.price_amount>0 THEN EXISTS (
                         SELECT 1 FROM chapter_versions v
                         JOIN storage_objects o ON o.id=v.storage_object_id
                         JOIN chapter_reader_manifests m ON m.chapter_id=c.id
                           AND m.version_id=v.id AND m.storage_object_id=o.id
                         WHERE v.chapter_id=c.id AND v.version_no=c.edit_revision
                           AND o.state='attached' AND o.object_kind='chapter'
                           AND o.verified_at IS NOT NULL
                       ) ELSE false END)) AS ready
           FROM chapters c
           LEFT JOIN chapter_publications p ON p.chapter_id=c.id
           LEFT JOIN chapter_working_drafts d ON d.chapter_id=c.id
           WHERE c.book_id=$1 AND NOT c.is_deleted AND c.author_draft_archived_at IS NULL
             AND NOT c.author_registration_release_pending
             AND NOT (c.visibility='public' AND p.version_id IS NOT NULL
                      AND NOT c.admin_hold
                      AND (c.reader_released_at IS NULL OR c.reader_released_at<=now()))
           WINDOW queue_order AS (ORDER BY COALESCE(c.display_order_key,
                   c.chapter_no::bigint*4294967296),c.id ROWS UNBOUNDED PRECEDING)
         ), ranked AS (
           SELECT chapter_no,title,position,gap,cumulative_gap,ready,
                  bool_and(ready) OVER () AS all_ready
           FROM candidates
         )
         SELECT chapter_no,title,position+cumulative_gap,all_ready,gap FROM ranked
         WHERE ready AND ($2::boolean OR position<=$3::bigint)
           AND ($5::integer[] IS NULL OR chapter_no=ANY($5))
         ORDER BY position OFFSET $4 LIMIT 101",
    ))
    .bind(book)
    .bind(selected.mode == "all")
    .bind(i64::from(selected.count))
    .bind(offset)
    .bind(numbers)
    .fetch_all(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)
}

async fn announcement_dates(
    tx: &mut Transaction<'_, Postgres>,
    book: i64,
    selected: &DelayedPreviewPolicy,
    rows: &[AnnouncedRow],
) -> Result<Vec<Option<String>>, AuthorError> {
    let absent = || vec![None; rows.len()];
    if !selected.show_dates || rows.is_empty() || !rows[0].3 {
        return Ok(absent());
    }
    let (schedule, _) = load_schedule(tx, book).await?;
    if !schedule.enabled {
        return Ok(absent());
    }
    let blocked: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM book_delayed_publication_settings s
         JOIN book_delayed_publication_occurrences o ON o.book_id=s.book_id
           AND o.schedule_revision=s.schedule_revision
           AND o.target_at=s.next_slot_at AND o.slot_index=s.next_slot_index
         WHERE s.book_id=$1 AND o.status='blocked')",
    )
    .bind(book)
    .fetch_one(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    if blocked {
        return Ok(absent());
    }
    let (target, cursor) = forecast_cursor(tx, book, &schedule).await?;
    let minutes = parse_publication_times(&schedule.publication_times)?;
    let positions = rows
        .iter()
        .map(|row| offset_slot(cursor, row.2 - 1, schedule.interval_days, minutes.len()))
        .collect::<Option<Vec<_>>>();
    let Some(positions) = positions else {
        return Ok(absent());
    };
    let (days, slots): (Vec<i32>, Vec<i32>) = positions
        .into_iter()
        .map(|(day, index)| (day, minutes[index]))
        .unzip();
    let dates: Vec<String> = sqlx::query_scalar(
        "SELECT to_char((($1::text::timestamptz AT TIME ZONE 'Europe/Moscow')::date
                     +u.day_offset)::timestamp+make_interval(mins=>u.slot_minute),'DD.MM.YYYY HH24:MI')
         FROM unnest($2::integer[],$3::integer[]) WITH ORDINALITY
              AS u(day_offset,slot_minute,position)
         ORDER BY u.position",
    )
    .bind(target)
    .bind(days)
    .bind(slots)
    .fetch_all(&mut **tx)
    .await
    .map_err(|_| AuthorError::Unavailable)?;
    if dates.len() != rows.len() {
        return Err(AuthorError::Unavailable);
    }
    Ok(dates.into_iter().map(Some).collect())
}

/// Only called after the live owner/session page query in the same snapshot.
/// Public visibility preferences do not restrict the author's own dates.
/// Rank over the entire queue, then filter the bounded requested TOC page.
pub(in crate::repositories::postgres) async fn owner_queue_dates(
    tx: &mut Transaction<'_, Postgres>,
    book: i64,
    numbers: &[i32],
) -> Result<BTreeMap<i32, Option<String>>, AuthorError> {
    if numbers.is_empty() {
        return Ok(BTreeMap::new());
    }
    let private = DelayedPreviewPolicy {
        mode: "all".into(),
        count: 1,
        show_dates: true,
        revision: 0,
    };
    let rows = ready_announcements(tx, book, &private, 0, Some(numbers)).await?;
    let dates = announcement_dates(tx, book, &private, &rows).await?;
    Ok(rows
        .into_iter()
        .zip(dates)
        .map(|((number, _, _, _, _), date)| (number, date))
        .collect())
}
