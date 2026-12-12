//! F-04: bounded public-only PostgreSQL projection for homepage/genre spotlights.
use crate::{
    domain::{SearchBook, SearchError},
    services::showcases::{
        HomePublicShelves, HomeShowcaseRepository, ReleaseShowcaseRepository,
        RisingShowcaseRepository, ShowcaseRepository,
    },
};
use async_trait::async_trait;
use sqlx::{PgPool, Row};

// Reuse the complete filtered SELECT in standalone and batched reads.
// Both statements use $1 for the cap; the latest shelf alone uses $2 for genre.
macro_rules! latest_public_sql {
    () => {
        "SELECT id,title,target_language,author_name,genres,tags,fandoms FROM books
             WHERE visibility='public' AND visibility_status='active' AND access_level='basic' AND lifecycle_status<>'pending_deletion' AND NOT admin_hold AND NOT is_deleted
               AND ($2::text IS NULL OR genres @> ARRAY[$2::text])
             ORDER BY id DESC LIMIT $1"
    };
}
macro_rules! recent_free_releases_sql {
    () => {
        "SELECT b.id,b.title,b.target_language,b.author_name,b.genres,b.tags,b.fandoms,
                    MAX(e.created_at) AS released_at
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
             LIMIT $1"
    };
}

const HOME_PUBLIC_SQL: &str = concat!(
    "WITH latest AS MATERIALIZED (",
    latest_public_sql!(),
    "), releases AS MATERIALIZED (",
    recent_free_releases_sql!(),
    ") SELECT 0::smallint AS shelf,row_number() OVER (ORDER BY id DESC) AS position,
              id,title,target_language,author_name,genres,tags,fandoms FROM latest
       UNION ALL
       SELECT 1::smallint AS shelf,row_number() OVER (ORDER BY released_at DESC,id DESC) AS position,
              id,title,target_language,author_name,genres,tags,fandoms FROM releases
       ORDER BY shelf,position"
);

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
impl HomeShowcaseRepository for PgShowcases {
    async fn home_public_shelves(&self, limit: usize) -> Result<HomePublicShelves, SearchError> {
        if !(1..=24).contains(&limit) {
            return Err(SearchError::Invalid);
        }
        // One checkout and statement, with the original independent LIMITs
        // and ordering. The common snapshot never bypasses live publication
        // or age/hold/deletion authority and is not retained between requests.
        let rows = sqlx::query(HOME_PUBLIC_SQL)
            .bind(i64::try_from(limit).map_err(|_| SearchError::Invalid)?)
            .bind(None::<&str>)
            .fetch_all(&self.pool)
            .await
            .map_err(|_| SearchError::Unavailable)?;
        let mut shelves = HomePublicShelves {
            latest: Vec::new(),
            releases: Vec::new(),
        };
        for row in rows {
            let shelf: i16 = row.try_get("shelf").map_err(|_| SearchError::Unavailable)?;
            let book = decode_book(row)?;
            match shelf {
                0 => shelves.latest.push(book),
                1 => shelves.releases.push(book),
                _ => return Err(SearchError::Unavailable),
            }
        }
        Ok(shelves)
    }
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
        let rows = sqlx::query(latest_public_sql!())
            .bind(i64::try_from(limit).map_err(|_| SearchError::Invalid)?)
            .bind(genre)
            .fetch_all(&self.pool)
            .await
            .map_err(|_| SearchError::Unavailable)?;
        rows.into_iter().map(decode_book).collect()
    }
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
        let rows = sqlx::query(recent_free_releases_sql!())
            .bind(i64::try_from(limit).map_err(|_| SearchError::Invalid)?)
            .fetch_all(&self.pool)
            .await
            .map_err(|_| SearchError::Unavailable)?;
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
