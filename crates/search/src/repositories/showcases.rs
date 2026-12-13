//! F-04: bounded public-only PostgreSQL projection for homepage/genre spotlights.
use crate::{
    domain::{SearchBook, SearchError},
    services::showcases::{
        ReleaseShowcaseRepository, RisingShowcaseRepository, ShowcaseRepository,
    },
};
use async_trait::async_trait;
use sqlx::{PgPool, Row};

#[derive(Clone)]
pub struct PgShowcases {
    pool: PgPool,
}

impl PgShowcases {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

fn decode_book(row: sqlx::postgres::PgRow) -> Result<SearchBook, SearchError> {
    let id: i64 = row.try_get("id").map_err(|_| SearchError::Unavailable)?;
    Ok(SearchBook {
        id: u64::try_from(id).map_err(|_| SearchError::Unavailable)?,
        title: row.try_get("title").map_err(|_| SearchError::Unavailable)?,
        language: row
            .try_get("target_language")
            .map_err(|_| SearchError::Unavailable)?,
        author_name: row
            .try_get("author_name")
            .map_err(|_| SearchError::Unavailable)?,
        genres: row
            .try_get("genres")
            .map_err(|_| SearchError::Unavailable)?,
        tags: row.try_get("tags").map_err(|_| SearchError::Unavailable)?,
        fandoms: row
            .try_get("fandoms")
            .map_err(|_| SearchError::Unavailable)?,
    })
}

#[async_trait]
impl ShowcaseRepository for PgShowcases {
    async fn latest_public(
        &self,
        genre: Option<&str>,
        limit: usize,
    ) -> Result<Vec<SearchBook>, SearchError> {
        // The partial books_public_id_idx supports descending ID order.
        // Never use cached lists without publication-version invalidation.
        let rows = sqlx::query(
            "SELECT id,title,target_language,author_name,genres,tags,fandoms FROM books
             WHERE visibility='public' AND visibility_status='active' AND access_level='basic' AND lifecycle_status<>'pending_deletion' AND NOT admin_hold AND NOT is_deleted
               AND ($1::text IS NULL OR genres @> ARRAY[$1::text])
             ORDER BY id DESC LIMIT $2",
        )
        .bind(genre)
        .bind(i64::try_from(limit).map_err(|_| SearchError::Invalid)?)
        .fetch_all(&self.pool)
        .await
        .map_err(|_| SearchError::Unavailable)?;
        rows.into_iter().map(decode_book).collect()
    }
}

// Compatibility for the explicitly supported installed historical schema.
// The exact original live authority query is used only if the new relation
// is absent, never as a retry after a timeout or permissions failure.
const LEGACY_RECENT_FREE_RELEASES_SQL: &str =
    "SELECT b.id,b.title,b.target_language,b.author_name,b.genres,b.tags,b.fandoms
             FROM books b
             JOIN chapters c ON c.book_id=b.id
             JOIN chapter_first_release_events e ON e.chapter_id=c.id
             JOIN chapter_publications p ON p.chapter_id=c.id
             JOIN chapter_versions v ON v.id=p.version_id AND v.chapter_id=c.id
             WHERE b.visibility='public' AND b.visibility_status='active'
               AND b.access_level='basic'
               AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
               AND NOT b.admin_hold AND NOT b.is_deleted
               AND c.visibility='public' AND c.access_level='free'
               AND NOT c.admin_hold AND NOT c.is_deleted
               AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
             GROUP BY b.id
             ORDER BY MAX(e.created_at) DESC,b.id DESC
             LIMIT $1";

// R3: ordered immutable release facts, then live authority before top-K.
const RECENT_FREE_RELEASES_SQL: &str = r#"WITH RECURSIVE chosen AS (
 (SELECT f.book_id,f.chapter_id,f.released_at,ARRAY[f.book_id] AS seen,1 AS n
 FROM public.home_release_facts f
JOIN LATERAL (
 SELECT 1 AS authorized
 FROM chapters c
JOIN books b ON b.id=c.book_id
JOIN chapter_publications p ON p.chapter_id=c.id
JOIN chapter_versions v ON v.id=p.version_id AND v.chapter_id=c.id
WHERE c.id=f.chapter_id AND c.book_id=f.book_id AND b.visibility='public' AND b.visibility_status='active'
               AND b.access_level='basic'
               AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
               AND NOT b.admin_hold AND NOT b.is_deleted
               AND c.visibility='public' AND c.access_level='free'
               AND NOT c.admin_hold AND NOT c.is_deleted
               AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
 OFFSET 0
) live ON true
WHERE true
              ORDER BY f.released_at DESC,f.book_id DESC,f.chapter_id DESC LIMIT 1)
 UNION ALL
 SELECT x.book_id,x.chapter_id,x.released_at,array_append(r.seen,x.book_id),r.n+1
 FROM chosen r
 CROSS JOIN LATERAL (
   SELECT f.book_id,f.chapter_id,f.released_at
   FROM public.home_release_facts f
JOIN LATERAL (
 SELECT 1 AS authorized
 FROM chapters c
JOIN books b ON b.id=c.book_id
JOIN chapter_publications p ON p.chapter_id=c.id
JOIN chapter_versions v ON v.id=p.version_id AND v.chapter_id=c.id
WHERE c.id=f.chapter_id AND c.book_id=f.book_id AND b.visibility='public' AND b.visibility_status='active'
               AND b.access_level='basic'
               AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
               AND NOT b.admin_hold AND NOT b.is_deleted
               AND c.visibility='public' AND c.access_level='free'
               AND NOT c.admin_hold AND NOT c.is_deleted
               AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
 OFFSET 0
) live ON true
WHERE true
             
     AND (f.released_at,f.book_id,f.chapter_id)<(r.released_at,r.book_id,r.chapter_id)
     AND f.book_id<>ALL(r.seen)
   ORDER BY f.released_at DESC,f.book_id DESC,f.chapter_id DESC LIMIT 1
 ) x
 WHERE r.n<$1
)
SELECT b.id,b.title,b.target_language,b.author_name,b.genres,b.tags,b.fandoms
FROM chosen r JOIN books b ON b.id=r.book_id
WHERE $1>0
ORDER BY r.released_at DESC,r.book_id DESC"#;

// Diagnostic only. One release binary, same schema, fixture and runner.
fn isolated_release_query() -> &'static str {
    static QUERY: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
    QUERY.get_or_init(|| {
        if std::env::var("GITHUB_ACTIONS").as_deref() == Ok("true")
            && std::env::var("GITHUB_REPOSITORY").as_deref() == Ok("calex794/tor")
            && std::env::var("GITHUB_HEAD_REF").as_deref() == Ok("i/tor-home-mixed-load-01")
            && std::env::var("DATABASE_URL").as_deref()
                == Ok("postgresql://tor_app:tor-load-ci-app@127.0.0.1:5432/tor_ci")
        {
            match std::env::var("TOR_CI_HOME_RELEASE_VARIANT").as_deref() {
                Ok("r0") => LEGACY_RECENT_FREE_RELEASES_SQL,
                Ok("r5") => include_str!("home_release_r5_probe.sql"),
                _ => RECENT_FREE_RELEASES_SQL,
            }
        } else {
            RECENT_FREE_RELEASES_SQL
        }
    })
}

#[async_trait]
impl ReleaseShowcaseRepository for PgShowcases {
    async fn recent_free_releases(&self, limit: usize) -> Result<Vec<SearchBook>, SearchError> {
        if !(1..=24).contains(&limit) {
            return Err(SearchError::Invalid);
        }
        // B owns immutable chapter_first_release_events. Editing an existing
        // chapter does not promote it, and a revoked publication disappears.
        // This is not a notification queue, popularity score or insertion order.
        let limit = i64::try_from(limit).map_err(|_| SearchError::Invalid)?;
        let rows = match sqlx::query(isolated_release_query())
            .bind(limit)
            .fetch_all(&self.pool)
            .await
        {
            Ok(rows) => rows,
            Err(error)
                if error
                    .as_database_error()
                    .is_some_and(|db| db.code().as_deref() == Some("42P01")) =>
            {
                let absent: bool =
                    sqlx::query_scalar("SELECT to_regclass('public.home_release_facts') IS NULL")
                        .fetch_one(&self.pool)
                        .await
                        .map_err(|_| SearchError::Unavailable)?;
                if !absent {
                    return Err(SearchError::Unavailable);
                }
                sqlx::query(LEGACY_RECENT_FREE_RELEASES_SQL)
                    .bind(limit)
                    .fetch_all(&self.pool)
                    .await
                    .map_err(|_| SearchError::Unavailable)?
            }
            Err(_) => return Err(SearchError::Unavailable),
        };
        rows.into_iter().map(decode_book).collect()
    }
}

/// Exact live SQL used for PostgreSQL EXPLAIN and 100k-row load checks.
pub const RISING_SHOWCASE_SQL: &str = "WITH periods AS (
               SELECT c.book_id, c.user_id,
                 MAX(CASE WHEN c.completed_at >= now() - interval '7 days'
                          THEN 1 ELSE 0 END) AS current_reader,
                 MAX(CASE WHEN c.completed_at < now() - interval '7 days'
                          THEN 1 ELSE 0 END) AS previous_reader
               FROM reader_chapter_completions c
               JOIN users u ON u.id=c.user_id AND u.account_state='active'
               JOIN books valid ON valid.id=c.book_id
               JOIN chapters chapter ON chapter.id=c.chapter_id
                 AND chapter.book_id=c.book_id
               JOIN chapter_publications publication ON publication.chapter_id=chapter.id
               JOIN chapter_versions edition ON edition.id=publication.version_id
                 AND edition.chapter_id=chapter.id
               JOIN outbox_events e ON e.id=c.source_event_id
                 AND e.event_type='ChapterCompletedV1'
                 AND e.schema_version=1 AND e.aggregate_kind='chapter'
                 AND e.aggregate_id=c.chapter_id
                 AND e.payload->>'user_id'=c.user_id::text
                 AND e.payload->>'book_id'=c.book_id::text
                 AND e.payload->>'chapter_id'=c.chapter_id::text
                 AND e.payload->>'version_id'=c.first_version_id::text
                 AND e.payload->>'authority'='C-verified-free-position'
               WHERE c.completed_at >= now() - interval '14 days'
                 AND c.purchase_id IS NULL
                 AND c.user_id<>valid.owner_user_id
                 AND valid.visibility='public'
                 AND valid.visibility_status='active'
                 AND valid.access_level='basic'
                 AND valid.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
                 AND NOT valid.admin_hold AND NOT valid.is_deleted
                 AND chapter.visibility='public' AND chapter.access_level='free'
                 AND NOT chapter.admin_hold AND NOT chapter.is_deleted
                 AND (chapter.reader_released_at IS NULL OR chapter.reader_released_at<=now())
               GROUP BY c.book_id,c.user_id
             ), growth AS (
               SELECT book_id,
                 SUM(current_reader) AS this_week,
                 SUM(previous_reader) AS last_week
               FROM periods GROUP BY book_id
               HAVING SUM(current_reader)>=3
                 AND SUM(current_reader)>SUM(previous_reader)
             )
             SELECT b.id,b.title,b.target_language,b.author_name,b.genres,b.tags,b.fandoms
             FROM growth g JOIN books b ON b.id=g.book_id
             ORDER BY (g.this_week-g.last_week) DESC,g.this_week DESC,b.id DESC
             LIMIT $1";

#[async_trait]
impl RisingShowcaseRepository for PgShowcases {
    async fn rising_free_readers(&self, limit: usize) -> Result<Vec<SearchBook>, SearchError> {
        if !(1..=24).contains(&limit) {
            return Err(SearchError::Invalid);
        }
        // Count unique C-verified readers, not views, likes or repeated chapter
        // completions. The two disjoint seven-day windows use committed C facts.
        // Only existing, currently public free publications are discoverable.
        let rows = sqlx::query(RISING_SHOWCASE_SQL)
            .bind(i64::try_from(limit).map_err(|_| SearchError::Invalid)?)
            .fetch_all(&self.pool)
            .await
            .map_err(|_| SearchError::Unavailable)?;
        rows.into_iter().map(decode_book).collect()
    }
}
