//! Unified read-only S049 inbox. Existing domain decision handlers own mutations.
use super::{book_content_reports::administrator, book_shares::BookShareError};
use sqlx::PgPool;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ReviewTab {
    Reports,
    Appeals,
    History,
}

impl ReviewTab {
    fn code(self) -> i16 {
        match self {
            Self::Reports => 1,
            Self::Appeals => 2,
            Self::History => 3,
        }
    }
}

#[derive(Clone, Copy)]
pub struct ReviewCursor {
    pub micros: i64,
    pub kind: i16,
    pub id: i64,
}

pub struct ReviewFilters<'a> {
    pub tab: ReviewTab,
    pub kind: Option<i16>,
    pub search: Option<&'a str>,
    pub newest_first: bool,
    pub after: Option<ReviewCursor>,
    pub limit: u16,
}

impl ReviewFilters<'_> {
    fn validate(&self) -> Result<(), BookShareError> {
        let kind_allowed = |kind| match self.tab {
            ReviewTab::Reports => (1..=5).contains(&kind),
            ReviewTab::Appeals => (6..=8).contains(&kind),
            ReviewTab::History => (1..=8).contains(&kind),
        };
        if !matches!(self.limit, 20 | 50 | 100)
            || self.kind.is_some_and(|kind| !kind_allowed(kind))
            || self
                .search
                .is_some_and(|value| value.len() > 120 || value.contains('\0'))
            || self.after.is_some_and(|cursor| {
                cursor.micros <= 0
                    || cursor.id <= 0
                    || !kind_allowed(cursor.kind)
                    || self.kind.is_some_and(|kind| kind != cursor.kind)
            })
        {
            return Err(BookShareError::Invalid);
        }
        Ok(())
    }
}

#[derive(sqlx::FromRow)]
pub struct ReviewItem {
    pub kind: i16,
    pub case_id: i64,
    pub sort_id: i64,
    pub micros: i64,
    pub time_msk: String,
    pub wait_seconds: i64,
    pub book_id: i64,
    pub book_title: Option<String>,
    pub chapter_id: Option<i64>,
    pub chapter_title: Option<String>,
    pub version_id: Option<i64>,
    pub comment_id: Option<i64>,
    pub reporter_id: i64,
    pub reporter_name: Option<String>,
    pub reporter_exists: bool,
    pub subject_id: Option<i64>,
    pub subject_name: Option<String>,
    pub subject_exists: bool,
    pub original_reviewer_id: Option<i64>,
    pub original_reviewer_name: Option<String>,
    pub original_reviewer_exists: bool,
    pub original_report_id: Option<i64>,
    pub hide_event_id: Option<i64>,
    pub reason: String,
    pub details: String,
    pub content: Option<String>,
    pub original_note: Option<String>,
    pub reviewer_id: Option<i64>,
    pub reviewer_name: Option<String>,
    pub reviewer_exists: bool,
    pub decision: Option<String>,
    pub decision_note: Option<String>,
    pub action: Option<String>,
}

#[derive(Clone, Copy)]
pub struct ReviewCounts {
    pub reports: i64,
    pub appeals: i64,
}

pub struct ReviewPage {
    pub actor: i64,
    pub counts: ReviewCounts,
    pub rows: Vec<ReviewItem>,
    pub next: Option<ReviewCursor>,
}

const COUNTS: &str = concat!(
    include_str!("admin_review_inbox/pending.sql"),
    " SELECT count(*) FILTER (WHERE kind<=5),count(*) FILTER (WHERE kind>=6) FROM pending"
);

const PENDING: &str = concat!(
    include_str!("admin_review_inbox/pending.sql"),
    ", cases AS (
        SELECT p.*,p.case_id AS sort_id,NULL::bigint AS reviewer_id,
               NULL::text AS decision,NULL::text AS decision_note,NULL::text AS action
        FROM pending p
    )",
    include_str!("admin_review_inbox/page.sql"),
);
const HISTORY: &str = concat!(
    include_str!("admin_review_inbox/history.sql"),
    include_str!("admin_review_inbox/page.sql"),
);

pub struct PgAdminReviewInbox {
    pool: PgPool,
}

impl PgAdminReviewInbox {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// One bounded page and one count projection, in a repeatable read snapshot
    /// with the same live role/session lock as the existing Book report queue.
    pub async fn page(
        &self,
        digest: &[u8; 32],
        filters: ReviewFilters<'_>,
    ) -> Result<ReviewPage, BookShareError> {
        filters.validate()?;
        let mut tx = self.pool.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
            .execute(&mut *tx)
            .await?;
        sqlx::query("SET LOCAL statement_timeout = '1500ms'")
            .execute(&mut *tx)
            .await?;
        sqlx::query("SET LOCAL lock_timeout = '250ms'")
            .execute(&mut *tx)
            .await?;
        let actor = administrator(&mut tx, digest).await?;
        let (reports, appeals): (i64, i64) = sqlx::query_as(COUNTS).fetch_one(&mut *tx).await?;
        let search = filters
            .search
            .map(str::trim)
            .filter(|value| !value.is_empty());
        let search_id = search.and_then(|value| value.parse::<i64>().ok());
        let sql = if filters.tab == ReviewTab::History {
            HISTORY
        } else {
            PENDING
        };
        let mut rows: Vec<ReviewItem> = sqlx::query_as(sql)
            .bind(filters.tab.code())
            .bind(filters.kind)
            .bind(search)
            .bind(search_id)
            .bind(filters.newest_first)
            .bind(filters.after.map(|cursor| cursor.micros))
            .bind(filters.after.map(|cursor| cursor.kind))
            .bind(filters.after.map(|cursor| cursor.id))
            .bind(i64::from(filters.limit) + 1)
            .fetch_all(&mut *tx)
            .await?;
        tx.commit().await?;
        let limit = usize::from(filters.limit);
        let more = rows.len() > limit;
        rows.truncate(limit);
        let next = if more {
            rows.last().map(|row| ReviewCursor {
                micros: row.micros,
                kind: row.kind,
                id: row.sort_id,
            })
        } else {
            None
        };
        Ok(ReviewPage {
            actor,
            counts: ReviewCounts { reports, appeals },
            rows,
            next,
        })
    }
}
