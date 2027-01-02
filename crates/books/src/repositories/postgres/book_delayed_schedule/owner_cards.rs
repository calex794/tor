//! H-04: page-bounded owner-card facts and the S058 queue forecast.
use super::{
    preview::{offset_slot, queue_facts_sql},
    PgAuthoring,
};
use crate::services::{authoring::AuthorError, book_delayed_schedule::on_cadence_day};
use sqlx::FromRow;
use std::collections::{HashMap, HashSet};

#[derive(Debug, FromRow)]
struct CardRow {
    id: i64,
    original_title: String,
    alternative_title: Option<String>,
    project_status: String,
    moderation: bool,
    catalog_section: String,
    genres: Vec<String>,
    tags: Vec<String>,
    registered_date: String,
    active: bool,
    enabled: bool,
    waiting: i64,
    blocked: bool,
    first_gap: i32,
    total_gap: i64,
    interval_days: i32,
    cursor_day: Option<i32>,
    cursor_index: Option<i32>,
    anchor_day: Option<i32>,
    recover: bool,
    today: i32,
    now_seconds: i32,
    minutes: Vec<i32>,
}

#[derive(Debug)]
pub struct OwnerBookCardFacts {
    pub id: i64,
    pub original_title: String,
    pub alternative_title: Option<String>,
    pub project_status: String,
    pub catalog_section: String,
    pub genres: Vec<String>,
    pub tags: Vec<String>,
    pub registered_date: String,
    pub enabled: bool,
    pub waiting: i64,
    pub blocked: bool,
    pub reserve_days: Option<i64>,
    pub next_moscow: Option<String>,
    pub last_moscow: Option<String>,
}

/// Account-wide snapshot of the existing S058 queue, without chapter bodies.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct WorkspaceOverviewQueue {
    pub waiting_enabled: i64,
    pub low_reserve: i64,
    pub moderation: i64,
}

fn overview_queue(rows: &[CardRow]) -> Result<WorkspaceOverviewQueue, AuthorError> {
    let mut result = WorkspaceOverviewQueue::default();
    for row in rows {
        if row.enabled {
            result.waiting_enabled = result.waiting_enabled.checked_add(row.waiting)
                .ok_or(AuthorError::Unavailable)?;
        }
        if reserve_key(row).is_some_and(|days| days < 3) {
            result.low_reserve += 1;
        }
        if row.moderation {
            result.moderation += 1;
        }
    }
    Ok(result)
}

#[derive(Debug, PartialEq, Eq)]
struct Forecast {
    first_day: i32,
    first_minute: i32,
    last_day: i32,
    last_minute: i32,
    reserve: i64,
}

fn effective_cursor(row: &CardRow) -> Option<(i32, i32)> {
    if !row.recover {
        return Some((row.cursor_day?, row.cursor_index?));
    }
    // Same recovery rule as missed_cursor_target: the first actual slot at
    // or after now, preserving the anchor and duplicate slot indices.
    let day = on_cadence_day(row.anchor_day?, row.today, row.interval_days).ok()?;
    if day > row.today {
        return Some((day, 0));
    }
    if let Some(index) = row.minutes.iter().position(|m| m * 60 >= row.now_seconds) {
        return Some((day, i32::try_from(index).ok()?));
    }
    Some((day.checked_add(row.interval_days)?, 0))
}

fn forecast(row: &CardRow) -> Option<Forecast> {
    if !row.enabled
        || !row.active
        || row.blocked
        || row.waiting <= 0
        || row.minutes.is_empty()
        || row.minutes.len() > 100
        || row.minutes.iter().any(|m| !(0..1440).contains(m))
        || row.minutes.windows(2).any(|p| p[0] > p[1])
    {
        return None;
    }
    let (day, cursor) = effective_cursor(row)?;
    let (first_days, first_index) = offset_slot(
        cursor,
        i64::from(row.first_gap),
        row.interval_days,
        row.minutes.len(),
    )?;
    let (last_days, last_index) = offset_slot(
        cursor,
        row.waiting.checked_sub(1)?.checked_add(row.total_gap)?,
        row.interval_days,
        row.minutes.len(),
    )?;
    let first_day = day.checked_add(first_days)?;
    let last_day = day.checked_add(last_days)?;
    // Bound the date conversion, also if a corrupt stored cursor is extreme.
    if !(0..=365_000).contains(&first_day) || !(0..=365_000).contains(&last_day) {
        return None;
    }
    Some(Forecast {
        first_day,
        first_minute: row.minutes[first_index],
        last_day,
        last_minute: row.minutes[last_index],
        reserve: (i64::from(last_day) - i64::from(row.today)).max(0),
    })
}

fn reserve_key(row: &CardRow) -> Option<i64> {
    if row.active
        && row.enabled
        && !row.blocked
        && row.waiting == 0
        && row.project_status != "completed"
    {
        return Some(0);
    }
    forecast(row).map(|forecast| forecast.reserve)
}

async fn read_queue_rows(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    actor: i64,
    ids: &[i64],
    details: bool,
    workspace: bool,
) -> Result<Vec<CardRow>, AuthorError> {
    sqlx::query_as::<_, CardRow>(concat!(
            "SELECT b.id,CASE WHEN $3 THEN b.original_title ELSE '' END AS original_title,
                    CASE WHEN $3 THEN (SELECT a.value FROM unnest(b.alt_titles) WITH ORDINALITY AS a(value,ord)
                     WHERE btrim(a.value)<>'' AND a.value<>b.title ORDER BY a.ord LIMIT 1) END AS alternative_title,
                    b.project_status,
                    (b.visibility_status='pending_moderation'
                       AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')) AS moderation,
                    CASE WHEN $3 THEN b.catalog_section ELSE '' END AS catalog_section,
                    CASE WHEN $3 THEN b.genres ELSE ARRAY[]::text[] END AS genres,
                    CASE WHEN $3 THEN b.tags ELSE ARRAY[]::text[] END AS tags,
                    CASE WHEN $3 THEN to_char(b.created_at AT TIME ZONE 'Europe/Moscow','DD.MM.YYYY') ELSE '' END AS registered_date,
                    (b.visibility='public' AND b.visibility_status='active'
                        AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')) AS active,
                    COALESCE(s.enabled,false) AS enabled,
                    facts.waiting,facts.blocked,facts.first_gap,facts.total_gap,
                    COALESCE(s.interval_days,1) AS interval_days,
                    ((s.next_slot_at AT TIME ZONE 'Europe/Moscow')::date-DATE '1970-01-01')::integer AS cursor_day,
                    s.next_slot_index AS cursor_index,
                    (s.anchor_date-DATE '1970-01-01')::integer AS anchor_day,
                    COALESCE(s.enabled AND s.next_slot_at<statement_timestamp()-interval '15 minutes'
                      AND NOT EXISTS (
                        SELECT 1 FROM book_delayed_publication_occurrences o
                        WHERE o.book_id=s.book_id AND o.schedule_revision=s.schedule_revision
                          AND o.target_at=s.next_slot_at AND o.slot_index=s.next_slot_index
                      ),false) AS recover,
                    ((statement_timestamp() AT TIME ZONE 'Europe/Moscow')::date-DATE '1970-01-01')::integer AS today,
                    ceil(extract(epoch FROM (statement_timestamp() AT TIME ZONE 'Europe/Moscow')::time))::integer AS now_seconds,
                    ARRAY(SELECT sl.minute_of_day FROM book_delayed_publication_slots sl
                          WHERE sl.book_id=b.id ORDER BY sl.slot_index LIMIT 101) AS minutes
             FROM books b
             LEFT JOIN book_delayed_publication_settings s ON s.book_id=b.id
             CROSS JOIN LATERAL (",
            queue_facts_sql!(""),
            ") facts
             WHERE b.id=ANY($2::BIGINT[])
               AND NOT b.is_deleted AND NOT b.admin_hold
               AND EXISTS (SELECT 1 FROM book_members m WHERE m.book_id=b.id
                   AND m.user_id=$1 AND m.is_active
                   AND ((m.role='owner' AND b.owner_user_id=$1)
                        OR ($4 AND m.role IN ('translator','moderator'))))"
        ))
        .bind(actor).bind(ids).bind(details).bind(workspace).fetch_all(&mut **tx).await
        .map_err(|_| AuthorError::Unavailable)
}

impl PgAuthoring {
    /// Same queue frontier/forecast as My Books, across the full current
    /// workspace. The session, scope and facts share a read-only snapshot.
    /// No partial count on overflow, timeout or revoked session.
    pub async fn workspace_overview_queue(
        &self,
        actor: i64,
        digest: &[u8; 32],
    ) -> Result<Option<WorkspaceOverviewQueue>, AuthorError> {
        use crate::services::owned_book_list::MAX_OWNER_SNAPSHOT_IDS;
        if actor <= 0 {
            return Err(AuthorError::Invalid);
        }
        let mut tx = self.pool.begin().await.map_err(|_| AuthorError::Unavailable)?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
            .execute(&mut *tx).await.map_err(|_| AuthorError::Unavailable)?;
        sqlx::query("SELECT set_config('statement_timeout','200ms',true),
                            set_config('lock_timeout','75ms',true),
                            set_config('transaction_timeout','300ms',true)")
            .execute(&mut *tx).await.map_err(|_| AuthorError::Unavailable)?;
        let ids = sqlx::query_scalar::<_, i64>(
            "SELECT b.id FROM book_members m
             JOIN books b ON b.id=m.book_id
             JOIN users u ON u.id=m.user_id AND u.account_state='active'
             JOIN sessions s ON s.user_id=u.id AND s.token_hash=$2
               AND s.revoked_at IS NULL AND s.expires_at>now()
             WHERE m.user_id=$1 AND m.is_active AND NOT b.is_deleted AND NOT b.admin_hold
               AND ((m.role='owner' AND b.owner_user_id=$1)
                    OR m.role IN ('translator','moderator'))
             ORDER BY b.id LIMIT $3",
        )
        .bind(actor).bind(digest.as_slice()).bind((MAX_OWNER_SNAPSHOT_IDS+1) as i64)
        .fetch_all(&mut *tx).await.map_err(|_| AuthorError::Unavailable)?;
        if ids.is_empty() {
            tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
            return Ok(None);
        }
        if ids.len() > MAX_OWNER_SNAPSHOT_IDS {
            return Err(AuthorError::Unavailable);
        }
        let rows = read_queue_rows(&mut tx, actor, &ids, false, true).await?;
        if rows.len() != ids.len() {
            return Err(AuthorError::Unavailable);
        }
        let summary = overview_queue(&rows)?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(Some(summary))
    }

    /// Exact same S058 forecast for the full frozen candidate set. Disabled,
    /// paused and completed-empty queues have no comparable reserve. An
    /// active unfinished empty queue has zero. No date formatting or text reads.
    pub async fn owner_queue_order_keys(
        &self,
        actor: i64,
        ids: &[i64],
    ) -> Result<HashMap<i64, Option<i64>>, AuthorError> {
        self.queue_order_keys(actor, ids, false).await
    }

    pub async fn workspace_queue_order_keys(
        &self,
        actor: i64,
        ids: &[i64],
    ) -> Result<HashMap<i64, Option<i64>>, AuthorError> {
        self.queue_order_keys(actor, ids, true).await
    }

    async fn queue_order_keys(
        &self,
        actor: i64,
        ids: &[i64],
        workspace: bool,
    ) -> Result<HashMap<i64, Option<i64>>, AuthorError> {
        use crate::services::owned_book_list::MAX_OWNER_SNAPSHOT_IDS;
        if actor <= 0
            || ids.len() > MAX_OWNER_SNAPSHOT_IDS
            || ids.iter().any(|id| *id <= 0)
            || ids.iter().copied().collect::<HashSet<_>>().len() != ids.len()
        {
            return Err(AuthorError::Invalid);
        }
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        let mut tx = self
            .pool
            .begin_with("BEGIN READ ONLY")
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        sqlx::query(
            "SELECT set_config('statement_timeout','2s',true),
                    set_config('lock_timeout','75ms',true),
                    set_config('transaction_timeout','2500ms',true)",
        )
        .execute(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        let rows = read_queue_rows(&mut tx, actor, ids, false, workspace).await?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(rows.iter().map(|row| (row.id, reserve_key(row))).collect())
    }

    /// Two bounded reads per page, independent of the number of books.
    /// No worker claims, per-book DB requests, or text/object downloads.
    pub async fn owned_book_card_facts(
        &self,
        actor: i64,
        ids: &[i64],
    ) -> Result<HashMap<i64, OwnerBookCardFacts>, AuthorError> {
        self.book_card_facts(actor, ids, false).await
    }

    pub async fn workspace_book_card_facts(
        &self,
        actor: i64,
        ids: &[i64],
    ) -> Result<HashMap<i64, OwnerBookCardFacts>, AuthorError> {
        self.book_card_facts(actor, ids, true).await
    }

    async fn book_card_facts(
        &self,
        actor: i64,
        ids: &[i64],
        workspace: bool,
    ) -> Result<HashMap<i64, OwnerBookCardFacts>, AuthorError> {
        if actor <= 0
            || ids.len() > 100
            || ids.iter().any(|id| *id <= 0)
            || ids.iter().copied().collect::<HashSet<_>>().len() != ids.len()
        {
            return Err(AuthorError::Invalid);
        }
        if ids.is_empty() {
            return Ok(HashMap::new());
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
        sqlx::query(
            "SELECT set_config('statement_timeout','750ms',true),
                    set_config('lock_timeout','75ms',true),
                    set_config('transaction_timeout','1500ms',true)",
        )
        .execute(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        let rows = read_queue_rows(&mut tx, actor, ids, true, workspace).await?;
        let mut result = HashMap::with_capacity(rows.len());
        let (mut keys, mut first_days, mut first_minutes, mut last_days, mut last_minutes) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for row in rows {
            let prediction = forecast(&row);
            if let Some(f) = &prediction {
                keys.push(row.id);
                first_days.push(f.first_day);
                first_minutes.push(f.first_minute);
                last_days.push(f.last_day);
                last_minutes.push(f.last_minute);
            }
            result.insert(
                row.id,
                OwnerBookCardFacts {
                    id: row.id,
                    original_title: row.original_title,
                    alternative_title: row.alternative_title,
                    project_status: row.project_status,
                    catalog_section: row.catalog_section,
                    genres: row.genres,
                    tags: row.tags,
                    registered_date: row.registered_date,
                    enabled: row.enabled,
                    waiting: row.waiting,
                    blocked: row.blocked || !row.active,
                    reserve_days: prediction.map(|f| f.reserve),
                    next_moscow: None,
                    last_moscow: None,
                },
            );
        }
        if !keys.is_empty() {
            let dates: Vec<(i64, String, String)> = sqlx::query_as(
                "SELECT id,
                    to_char((DATE '1970-01-01'+fd)::timestamp+make_interval(mins=>fm),'DD.MM.YYYY HH24:MI'),
                    to_char((DATE '1970-01-01'+ld)::timestamp+make_interval(mins=>lm),'DD.MM.YYYY HH24:MI')
                 FROM unnest($1::bigint[],$2::integer[],$3::integer[],$4::integer[],$5::integer[])
                      AS forecast(id,fd,fm,ld,lm)"
            ).bind(&keys).bind(&first_days).bind(&first_minutes).bind(&last_days)
                .bind(&last_minutes).fetch_all(&mut *tx).await
                .map_err(|_| AuthorError::Unavailable)?;
            if dates.len() != keys.len() {
                return Err(AuthorError::Unavailable);
            }
            for (id, first, last) in dates {
                let item = result.get_mut(&id).ok_or(AuthorError::Unavailable)?;
                item.next_moscow = Some(first);
                item.last_moscow = Some(last);
            }
        }
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn row() -> CardRow {
        CardRow {
            id: 1,
            original_title: String::new(),
            alternative_title: None,
            project_status: String::new(),
            moderation: false,
            catalog_section: String::new(),
            genres: vec![],
            tags: vec![],
            registered_date: String::new(),
            active: true,
            enabled: true,
            waiting: 4,
            blocked: false,
            first_gap: 1,
            total_gap: 2,
            interval_days: 2,
            cursor_day: Some(20_000),
            cursor_index: Some(1),
            anchor_day: Some(20_000),
            recover: false,
            today: 20_000,
            now_seconds: 0,
            minutes: vec![360, 360, 1080],
        }
    }

    #[test]
    fn reserve_uses_slots_and_gaps_not_average_frequency() {
        let mut r = row();
        assert_eq!(
            forecast(&r),
            Some(Forecast {
                first_day: 20_000,
                first_minute: 1080,
                last_day: 20_004,
                last_minute: 360,
                reserve: 4,
            })
        );
        r.blocked = true;
        assert!(forecast(&r).is_none());
        r.blocked = false;
        r.active = false;
        assert!(forecast(&r).is_none());
        r.active = true;
        r.enabled = false;
        assert!(forecast(&r).is_none());
    }

    #[test]
    fn reserve_order_excludes_non_comparable_queues() {
        let mut r = row();
        assert_eq!(reserve_key(&r), Some(4));
        r.waiting = 0;
        assert_eq!(reserve_key(&r), Some(0));
        r.project_status = "completed".into();
        assert_eq!(reserve_key(&r), None);
        r.project_status = "ongoing".into();
        r.blocked = true;
        assert_eq!(reserve_key(&r), None);
        r.blocked = false;
        r.enabled = false;
        assert_eq!(reserve_key(&r), None);
    }

    #[test]
    fn overview_uses_existing_reserve_keys_and_only_enabled_queues() {
        let normal = row();
        let mut empty = row();
        empty.waiting = 0;
        let mut paused = row();
        paused.enabled = false;
        let mut blocked = row();
        blocked.blocked = true;
        let mut moderation = row();
        moderation.active = false;
        moderation.enabled = false;
        moderation.moderation = true;
        let summary = overview_queue(&[normal, empty, paused, blocked, moderation]).unwrap();
        assert_eq!(summary.waiting_enabled, 8);
        assert_eq!(summary.low_reserve, 1);
        assert_eq!(summary.moderation, 1);
    }

    #[test]
    fn recovery_preserves_anchor_and_exact_duplicate_slot_index() {
        let mut r = row();
        r.recover = true;
        r.today = 20_001;
        assert_eq!(effective_cursor(&r), Some((20_002, 0)));
        r.today = 20_002;
        r.now_seconds = 360 * 60;
        assert_eq!(effective_cursor(&r), Some((20_002, 0)));
        r.now_seconds += 1;
        assert_eq!(effective_cursor(&r), Some((20_002, 2)));
        r.now_seconds = 1080 * 60 + 1;
        assert_eq!(effective_cursor(&r), Some((20_004, 0)));
    }
}
