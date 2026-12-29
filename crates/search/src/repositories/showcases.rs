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
    session_digest: Option<[u8; 32]>,
}

impl PgShowcases {
    pub fn new(pool: PgPool) -> Self {
        Self {
            pool,
            session_digest: None,
        }
    }

    /// Only the server's cookie digest is accepted; SQL resolves the live actor.
    /// A missing, expired or revoked session has ordinary guest visibility.
    pub fn with_session_digest(mut self, digest: Option<[u8; 32]>) -> Self {
        self.session_digest = digest;
        self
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

// The public/age predicate is independent of personalization. These fixed
// fragments are compiled into separate prepared SQL for guests and sessions.
// Resolve the reader from an active session in the same statement as discovery.
macro_rules! reader_id {
    ($digest:literal) => {
        concat!(
            "(SELECT u.id FROM sessions s JOIN users u ON u.id=s.user_id
               WHERE s.token_hash=",
            $digest,
            "::bytea AND s.revoked_at IS NULL AND s.expires_at>now()
                 AND u.account_state='active')"
        )
    };
}

macro_rules! reader_filter {
    ($digest:literal) => {
        concat!(
            " AND NOT EXISTS(SELECT 1 FROM rec_book_preferences p WHERE p.user_id=",
            reader_id!($digest),
            " AND p.book_id=b.id AND p.hidden AND p.expires_at>now())
               AND NOT EXISTS(SELECT 1 FROM rec_topic_preferences p WHERE p.user_id=",
            reader_id!($digest),
            " AND (b.genres && p.excluded_genres OR b.tags && p.excluded_tags
                   OR b.fandoms && p.excluded_fandoms
                   OR b.owner_user_id=ANY(p.excluded_owner_ids))) "
        )
    };
}

macro_rules! latest_sql {
    ($filter:expr) => {
        concat!(
            "SELECT b.id,b.title,b.target_language,b.author_name,b.genres,b.tags,b.fandoms
             FROM books b
             WHERE b.visibility='public' AND b.visibility_status='active'
               AND b.access_level='basic' AND b.lifecycle_status<>'pending_deletion'
               AND NOT b.admin_hold AND NOT b.is_deleted
               AND ($1::text IS NULL OR b.genres @> ARRAY[$1::text])",
            $filter,
            " ORDER BY b.id DESC LIMIT $2"
        )
    };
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
        let sql = if self.session_digest.is_some() {
            latest_sql!(reader_filter!("$3"))
        } else {
            latest_sql!("")
        };
        let query = sqlx::query(sql)
            .bind(genre)
            .bind(i64::try_from(limit).map_err(|_| SearchError::Invalid)?);
        let query = match &self.session_digest {
            Some(digest) => query.bind(digest.as_slice()),
            None => query,
        };
        let rows = query
            .fetch_all(&self.pool)
            .await
            .map_err(|_| SearchError::Unavailable)?;
        rows.into_iter().map(decode_book).collect()
    }
}

/// Chapter and timestamp from the exact selected first-release fact.
#[derive(Clone, Debug)]
pub struct ReleaseDetails {
    pub chapter_id: u64,
    pub chapter_no: String,
    pub chapter_title: String,
    pub released_utc: String,
}

#[derive(Clone, Debug)]
pub struct ReleasedBook {
    pub book: SearchBook,
    // Legacy schemas have no ordered projection. Do not invent a chapter.
    pub chapter: Option<ReleaseDetails>,
}

macro_rules! release_sql {
    ($filter:expr) => {
        concat!(
            "SELECT b.id,b.title,b.target_language,b.author_name,b.genres,b.tags,b.fandoms,
               NULL::bigint AS release_chapter_id,NULL::text AS release_chapter_no,
               NULL::text AS release_chapter_title,NULL::text AS released_utc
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
               AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())",
            $filter,
            " GROUP BY b.id ORDER BY MAX(e.created_at) DESC,b.id DESC LIMIT $1"
        )
    };
}

// R5 walks ordered release facts. Keep the same live chapter, book and
// session predicates before LIMIT in the initial and recursive branches.
macro_rules! authorized_release_book {
    () => {
        "b.id=f.book_id AND b.visibility='public' AND b.visibility_status='active'
               AND b.access_level='basic'
               AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
               AND NOT b.admin_hold AND NOT b.is_deleted"
    };
}

macro_rules! authorized_release_live {
    () => {
        "JOIN LATERAL (
 SELECT 1 AS authorized FROM chapters c
        JOIN chapter_publications p ON p.chapter_id=c.id
        JOIN chapter_versions v ON v.id=p.version_id AND v.chapter_id=c.id
 WHERE c.id=f.chapter_id AND c.book_id=f.book_id AND c.visibility='public' AND c.access_level='free'
               AND NOT c.admin_hold AND NOT c.is_deleted
               AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
 OFFSET 0
) live ON true"
    };
}

macro_rules! authorized_release {
    ($filter:expr) => {
        concat!(
            "FROM public.home_release_facts f
JOIN books b ON ",
            authorized_release_book!(),
            "
",
            authorized_release_live!(),
            "
WHERE true ",
            $filter
        )
    };
}

macro_rules! ordered_release_sql {
    ($filter:expr) => {
        concat!(
            "WITH RECURSIVE chosen AS (
 (SELECT f.book_id,f.chapter_id,f.released_at,ARRAY[f.book_id] AS seen,1 AS n ",
            authorized_release!($filter),
            "              ORDER BY f.released_at DESC,f.book_id DESC,f.chapter_id DESC LIMIT 1)
 UNION ALL
 SELECT x.book_id,x.chapter_id,x.released_at,array_append(r.seen,x.book_id),r.n+1
 FROM chosen r
 CROSS JOIN LATERAL (
   SELECT f.book_id,f.chapter_id,f.released_at ",
            authorized_release!($filter),
            "     AND (f.released_at,f.book_id,f.chapter_id)<(r.released_at,r.book_id,r.chapter_id)
     AND f.book_id<>ALL(r.seen)
   ORDER BY f.released_at DESC,f.book_id DESC,f.chapter_id DESC LIMIT 1
 ) x
 WHERE r.n<$1
)
SELECT b.id,b.title,b.target_language,b.author_name,b.genres,b.tags,b.fandoms,
       r.chapter_id AS release_chapter_id,c.chapter_no::text AS release_chapter_no,
       c.title AS release_chapter_title,
       to_char(r.released_at AT TIME ZONE 'UTC','DD.MM.YYYY HH24:MI') AS released_utc
FROM chosen r JOIN books b ON b.id=r.book_id
JOIN chapters c ON c.id=r.chapter_id AND c.book_id=b.id
WHERE $1>0
ORDER BY r.released_at DESC,r.book_id DESC "
        )
    };
}

impl PgShowcases {
    /// Preserve R5 ordering, visibility and exclusions. Additional columns
    /// are taken from the same authorized row, not a second release scan.
    pub async fn recent_free_release_rows(
        &self,
        limit: usize,
    ) -> Result<Vec<ReleasedBook>, SearchError> {
        if !(1..=24).contains(&limit) {
            return Err(SearchError::Invalid);
        }
        // B owns immutable chapter_first_release_events. Editing an existing
        // chapter does not promote it, and a revoked publication disappears.
        // This is not a notification queue, popularity score or insertion order.
        let limit = i64::try_from(limit).map_err(|_| SearchError::Invalid)?;
        let fetch = |sql: &'static str| {
            let query = sqlx::query(sql).bind(limit);
            let query = match &self.session_digest {
                Some(digest) => query.bind(digest.as_slice()),
                None => query,
            };
            query.fetch_all(&self.pool)
        };
        let (ordered, legacy) = if self.session_digest.is_some() {
            (
                ordered_release_sql!(reader_filter!("$2")),
                release_sql!(reader_filter!("$2")),
            )
        } else {
            (ordered_release_sql!(""), release_sql!(""))
        };
        let rows = match fetch(ordered).await {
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
                fetch(legacy).await.map_err(|_| SearchError::Unavailable)?
            }
            Err(_) => return Err(SearchError::Unavailable),
        };
        let mut seen = std::collections::HashSet::new();
        if rows.len() > limit as usize {
            return Err(SearchError::Unavailable);
        }
        rows.into_iter()
            .map(|row| {
                let chapter_id: Option<i64> = row
                    .try_get("release_chapter_id")
                    .map_err(|_| SearchError::Unavailable)?;
                let chapter = chapter_id
                    .map(|id| {
                        Ok::<_, SearchError>(ReleaseDetails {
                            chapter_id: u64::try_from(id).map_err(|_| SearchError::Unavailable)?,
                            chapter_no: row
                                .try_get("release_chapter_no")
                                .map_err(|_| SearchError::Unavailable)?,
                            chapter_title: row
                                .try_get("release_chapter_title")
                                .map_err(|_| SearchError::Unavailable)?,
                            released_utc: row
                                .try_get("released_utc")
                                .map_err(|_| SearchError::Unavailable)?,
                        })
                    })
                    .transpose()?;
                let book = decode_book(row)?;
                if book.id == 0 || !seen.insert(book.id) {
                    return Err(SearchError::Unavailable);
                }
                Ok(ReleasedBook { book, chapter })
            })
            .collect()
    }
}

#[async_trait]
impl ReleaseShowcaseRepository for PgShowcases {
    async fn recent_free_releases(&self, limit: usize) -> Result<Vec<SearchBook>, SearchError> {
        Ok(self
            .recent_free_release_rows(limit)
            .await?
            .into_iter()
            .map(|row| row.book)
            .collect())
    }
}

// The weekly growth and daily popularity projections share the same C proof
// and current publication gate. Only the time range and owner rule differ.
macro_rules! verified_free_reader_source {
    ($window:literal, $owner:literal) => {
        concat!(
            "               FROM reader_chapter_completions c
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
               WHERE ",
            $window,
            "
                 AND c.purchase_id IS NULL
                 AND ",
            $owner,
            "
                 AND valid.visibility='public'
                 AND valid.visibility_status='active'
                 AND valid.access_level='basic'
                 AND valid.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
                 AND NOT valid.admin_hold AND NOT valid.is_deleted
                 AND chapter.visibility='public' AND chapter.access_level='free'
                 AND NOT chapter.admin_hold AND NOT chapter.is_deleted
                 AND (chapter.reader_released_at IS NULL OR chapter.reader_released_at<=now())
"
        )
    };
}

mod release_feed;
pub use release_feed::{ReleaseFeedCursor, ReleaseFeedFact, ReleaseFeedFilter, ReleaseFeedPage};

mod co_read;
pub use co_read::CoReadCache;
mod home_extras;
pub use home_extras::HomeCardMeta;
mod popularity;
pub use popularity::{
    DayPopularity, DayPopularityCache, DayPopularitySnapshot, HomeRankEntry, HomeRankGeneration,
    HomeRankPeriod, HomeRanksCache, PeriodScore, DAY_POPULARITY_SQL, MAX_PERIOD_SCORE_BATCH,
    PERIOD_POPULARITY_LAST_SEEN_SQL, PERIOD_POPULARITY_REFERENCE_SQL,
};

macro_rules! rising_sql {
    ($filter:expr) => {
        concat!(
            "WITH periods AS (
               SELECT c.book_id, c.user_id,
                 MAX(CASE WHEN c.completed_at >= now() - interval '7 days'
                          THEN 1 ELSE 0 END) AS current_reader,
                 MAX(CASE WHEN c.completed_at < now() - interval '7 days'
                          THEN 1 ELSE 0 END) AS previous_reader
",
            verified_free_reader_source!(
                "c.completed_at >= now() - interval '14 days'",
                "c.user_id<>valid.owner_user_id"
            ),
            "               GROUP BY c.book_id,c.user_id
             ), growth AS (
               SELECT book_id,
                 SUM(current_reader) AS this_week,
                 SUM(previous_reader) AS last_week
               FROM periods GROUP BY book_id
               HAVING SUM(current_reader)>=3
                 AND SUM(current_reader)>SUM(previous_reader)
             )
             SELECT b.id,b.title,b.target_language,b.author_name,b.genres,b.tags,b.fandoms
             FROM growth g JOIN books b ON b.id=g.book_id WHERE true",
            $filter,
            " ORDER BY (g.this_week-g.last_week) DESC,g.this_week DESC,b.id DESC LIMIT $1"
        )
    };
}

/// Exact live guest SQL used for PostgreSQL EXPLAIN and 100k-row load checks.
pub const RISING_SHOWCASE_SQL: &str = rising_sql!("");
const READER_RISING_SHOWCASE_SQL: &str = rising_sql!(reader_filter!("$2"));

#[async_trait]
impl RisingShowcaseRepository for PgShowcases {
    async fn rising_free_readers(&self, limit: usize) -> Result<Vec<SearchBook>, SearchError> {
        if !(1..=24).contains(&limit) {
            return Err(SearchError::Invalid);
        }
        // Count unique C-verified readers, not views, likes or repeated chapter
        // completions. The two disjoint seven-day windows use committed C facts.
        // Only existing, currently public free publications are discoverable.
        let sql = if self.session_digest.is_some() {
            READER_RISING_SHOWCASE_SQL
        } else {
            RISING_SHOWCASE_SQL
        };
        let query = sqlx::query(sql).bind(i64::try_from(limit).map_err(|_| SearchError::Invalid)?);
        let query = match &self.session_digest {
            Some(digest) => query.bind(digest.as_slice()),
            None => query,
        };
        let rows = query
            .fetch_all(&self.pool)
            .await
            .map_err(|_| SearchError::Unavailable)?;
        rows.into_iter().map(decode_book).collect()
    }
}
