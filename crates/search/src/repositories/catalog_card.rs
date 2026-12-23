//! Catalogue presentation is an authorized batch over an already bounded page.
use super::PgSearch;
use crate::domain::{catalog_card::CatalogCardMeta, SearchError};
use sqlx::Row;
use std::collections::BTreeMap;

// Reuse the catalog gate, the public profile redaction, the canonical TOC
// publication intersection and F-05 rating facts. No private chapter content.
// First-release timestamps come from the source event (also present in the
// frozen analytics fixture), not the later HOME-only ordered projection.
const SQL: &str = "
SELECT books.id, original_title, alt_titles, original_language, project_status,
       books.access_level, catalog_section, left(description, 1200) AS excerpt,
       char_length(description)>1200 AS truncated, tags, fandoms,
       creator.public_name, ch.chapter_count, ch.last_release_utc,
       ratings.work_sum, ratings.work_votes, ratings.translation_sum, ratings.translation_votes
FROM books
LEFT JOIN LATERAL (
    SELECT COALESCE(NULLIF(CASE WHEN strpos(lower(u.display_name),u.email_normalized)=0
               THEN u.display_name END,''),s.handle) AS public_name
    FROM users u LEFT JOIN account_settings s ON s.user_id=u.id
    WHERE u.id=books.owner_user_id AND u.account_state='active'
      AND EXISTS (SELECT 1 FROM book_members m WHERE m.book_id=books.id
                  AND m.user_id=u.id AND m.role='owner' AND m.is_active)
) creator ON TRUE
CROSS JOIN LATERAL (
    SELECT count(*)::bigint AS chapter_count,
           to_char(max(f.created_at) AT TIME ZONE 'UTC','YYYY-MM-DD HH24:MI') AS last_release_utc
    FROM chapters c
    JOIN chapter_publications p ON p.chapter_id=c.id
    JOIN chapter_versions v ON v.id=p.version_id AND v.chapter_id=c.id
    LEFT JOIN chapter_first_release_events f ON f.chapter_id=c.id
    WHERE c.book_id=books.id AND c.visibility='public' AND NOT c.admin_hold
      AND NOT c.is_deleted AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
) ch
CROSS JOIN LATERAL (
    SELECT coalesce(sum(rating::bigint) FILTER (WHERE rating_kind='work'),0)::bigint AS work_sum,
           count(*) FILTER (WHERE rating_kind='work')::bigint AS work_votes,
           coalesce(sum(rating::bigint) FILTER (WHERE rating_kind='translation'),0)::bigint AS translation_sum,
           count(*) FILTER (WHERE rating_kind='translation')::bigint AS translation_votes
    FROM user_book_star_ratings r WHERE r.book_id=books.id
) ratings
WHERE visibility='public' AND visibility_status='active' AND access_level='basic'
  AND lifecycle_status<>'pending_deletion' AND NOT admin_hold AND NOT is_deleted
  AND books.id=ANY($1::bigint[])";

impl PgSearch {
    pub async fn catalog_card_metadata(
        &self,
        ids: &[u64],
    ) -> Result<BTreeMap<u64, CatalogCardMeta>, SearchError> {
        if ids.is_empty() {
            return Ok(BTreeMap::new());
        }
        if ids.len() > 100 {
            return Err(SearchError::Invalid);
        }
        let ids = ids
            .iter()
            .map(|&id| i64::try_from(id).map_err(|_| SearchError::Invalid))
            .collect::<Result<Vec<_>, _>>()?;
        let scope = self.catalog_scope();
        let sql = scope.sql(SQL, 2);
        // Keep the anonymous query unchanged. Recheck the live session in
        // this statement and reuse the published-chapter aggregate.
        let sql = if scope.digest.is_some() {
            sql.replacen(
                "SELECT books.id,",
                "SELECT books.id, ch.read_count, ch.new_chapters,
                 EXISTS (SELECT 1 FROM reader_library_items li
                         WHERE li.user_id=viewer.id AND li.book_id=books.id) AS saved,",
                1,
            )
            .replacen(
                "FROM books",
                "FROM books
                 LEFT JOIN (
                    SELECT u.id FROM sessions s JOIN users u ON u.id=s.user_id
                    WHERE s.token_hash=$2::bytea AND s.revoked_at IS NULL
                      AND s.expires_at>now() AND u.account_state='active'
                 ) viewer ON TRUE
                 LEFT JOIN reader_book_positions progress
                   ON progress.user_id=viewer.id AND progress.book_id=books.id",
                1,
            )
            .replacen(
                "AS chapter_count,",
                "AS chapter_count,
                 count(done.chapter_id) AS read_count,
                 count(*) FILTER (WHERE done.chapter_id IS NULL AND
                   COALESCE(f.created_at,c.reader_released_at)>progress.updated_at) AS new_chapters,",
                1,
            )
            .replacen(
                "FROM chapters c",
                "FROM chapters c
                 LEFT JOIN reader_chapter_completions done
                   ON done.user_id=viewer.id AND done.book_id=c.book_id AND done.chapter_id=c.id",
                1,
            )
        } else {
            sql.into_owned()
        };
        // Only checked-in SQL fragments are composed. IDs and digest are bound.
        let mut query = sqlx::query(sqlx::AssertSqlSafe(sql)).bind(&ids);
        if let Some(digest) = scope.digest {
            query = query.bind(digest.as_slice());
        }
        if let Some(extra) = scope.extra_json {
            query = query.bind(extra);
        }
        let rows = super::catalog_age::catalog_fetch!(scope, &self.pool, query, fetch_all)
            .map_err(|_| SearchError::Unavailable)?;
        rows.into_iter()
            .map(|row| {
                let read = || -> Result<CatalogCardMeta, sqlx::Error> {
                    let id: i64 = row.try_get("id")?;
                    let count: i64 = row.try_get("chapter_count")?;
                    let section: String = row.try_get("catalog_section")?;
                    let (saved, read_count, new_chapters) = if scope.digest.is_some() {
                        (
                            row.try_get("saved")?,
                            row.try_get("read_count")?,
                            row.try_get("new_chapters")?,
                        )
                    } else {
                        (false, 0, 0)
                    };
                    Ok(CatalogCardMeta {
                        saved,
                        read_count,
                        new_chapters,
                        id: u64::try_from(id)
                            .map_err(|_| sqlx::Error::Protocol("invalid book id".into()))?,
                        original_title: row.try_get("original_title")?,
                        alternative_titles: row.try_get("alt_titles")?,
                        original_language: row.try_get("original_language")?,
                        project_status: row.try_get("project_status")?,
                        age: row.try_get("access_level")?,
                        creator_name: row.try_get("public_name")?,
                        creator_is_translator: matches!(
                            section.as_str(),
                            "novels/chinese"
                                | "novels/korean"
                                | "novels/japanese"
                                | "novels/english"
                                | "fanfic/translated"
                        ),
                        description: row.try_get("excerpt")?,
                        description_truncated: row.try_get("truncated")?,
                        tags: row.try_get("tags")?,
                        fandoms: row.try_get("fandoms")?,
                        chapter_count: u64::try_from(count)
                            .map_err(|_| sqlx::Error::Protocol("invalid chapter count".into()))?,
                        last_release_utc: row.try_get("last_release_utc")?,
                        work_sum: row.try_get("work_sum")?,
                        work_votes: row.try_get("work_votes")?,
                        translation_sum: row.try_get("translation_sum")?,
                        translation_votes: row.try_get("translation_votes")?,
                    })
                };
                let metadata = read().map_err(|_| SearchError::Unavailable)?;
                Ok((metadata.id, metadata))
            })
            .collect()
    }
}

impl PgSearch {
    /// Public creator shelf; ownership and the live catalogue ACL are checked
    /// together before LIMIT. No draft or purchased chapter text is selected.
    pub async fn public_creator_books(
        &self,
        creator: i64,
    ) -> Result<Vec<(i64, String)>, SearchError> {
        if creator <= 0 {
            return Err(SearchError::Invalid);
        }
        const SQL: &str = "
            SELECT books.id,books.title FROM books
            WHERE visibility='public' AND visibility_status='active'
              AND access_level='basic' AND NOT admin_hold AND NOT is_deleted
              AND lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
              AND owner_user_id=$1
              AND EXISTS (SELECT 1 FROM users u WHERE u.id=$1 AND u.account_state='active')
              AND EXISTS (SELECT 1 FROM book_members m WHERE m.book_id=books.id
                          AND m.user_id=$1 AND m.role='owner' AND m.is_active)
            ORDER BY books.id DESC LIMIT 24";
        let sql = super::catalog::scoped_sql(SQL, self.viewer_digest.as_ref(), 2);
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| SearchError::Unavailable)?;
        sqlx::query("SET LOCAL statement_timeout = '750ms'")
            .execute(&mut *tx)
            .await
            .map_err(|_| SearchError::Unavailable)?;
        let mut query =
            sqlx::query_as::<_, (i64, String)>(sqlx::AssertSqlSafe(sql.into_owned())).bind(creator);
        if let Some(digest) = self.viewer_digest.as_ref() {
            query = query.bind(digest.as_slice());
        }
        let rows = query
            .fetch_all(&mut *tx)
            .await
            .map_err(|_| SearchError::Unavailable)?;
        tx.commit().await.map_err(|_| SearchError::Unavailable)?;
        Ok(rows)
    }
}

impl PgSearch {
    /// Metadata for a bounded, already selected private library page. The
    /// session is mandatory even for BASIC. This read-only projection uses
    /// the same owner, publication, completion and rating facts as catalogue
    /// cards, but does not select descriptions, taxonomy or chapter bodies.
    pub async fn library_card_metadata(
        &self,
        ids: &[i64],
    ) -> Result<BTreeMap<i64, crate::domain::catalog_card::LibraryCardMeta>, SearchError> {
        use crate::domain::catalog_card::LibraryCardMeta;

        let digest = self.viewer_digest.as_ref().ok_or(SearchError::Invalid)?;
        if ids.len() > 100 || ids.iter().any(|id| *id <= 0) {
            return Err(SearchError::Invalid);
        }
        if ids.is_empty() {
            return Ok(BTreeMap::new());
        }
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| SearchError::Unavailable)?;
        sqlx::query("SET LOCAL statement_timeout = '750ms'")
            .execute(&mut *tx)
            .await
            .map_err(|_| SearchError::Unavailable)?;
        let rows = sqlx::query(
            "WITH actor AS MATERIALIZED (
                 SELECT u.id,u.adult_enabled FROM sessions s JOIN users u ON u.id=s.user_id
                 WHERE s.token_hash=$2::bytea AND s.revoked_at IS NULL
                   AND s.expires_at>now() AND u.account_state='active'
             )
             SELECT b.id,creator.public_name,creator.handle,b.catalog_section,
                    b.project_status,b.access_level,ch.published,ch.completed,ch.new_chapters,
                    ratings.work_sum,ratings.work_votes,
                    EXISTS (SELECT 1 FROM reader_book_follows f
                            WHERE f.user_id=a.id AND f.book_id=b.id) AS following
             FROM books b CROSS JOIN actor a
             LEFT JOIN LATERAL (
                 SELECT CASE WHEN strpos(lower(u.display_name),u.email_normalized)=0
                             THEN NULLIF(u.display_name,'') END AS public_name,s.handle
                 FROM users u LEFT JOIN account_settings s ON s.user_id=u.id
                 WHERE u.id=b.owner_user_id AND u.account_state='active'
                   AND EXISTS (SELECT 1 FROM book_members m WHERE m.book_id=b.id
                         AND m.user_id=u.id AND m.role='owner' AND m.is_active)
             ) creator ON TRUE
             LEFT JOIN reader_book_positions progress
               ON progress.user_id=a.id AND progress.book_id=b.id
             CROSS JOIN LATERAL (
                 SELECT count(*)::bigint AS published,count(done.chapter_id)::bigint AS completed,
                        count(*) FILTER (WHERE done.chapter_id IS NULL AND
                          COALESCE(f.created_at,c.reader_released_at)>progress.updated_at)::bigint AS new_chapters
                 FROM chapters c
                 JOIN chapter_publications p ON p.chapter_id=c.id
                 JOIN chapter_versions v ON v.id=p.version_id AND v.chapter_id=c.id
                 LEFT JOIN reader_chapter_completions done
                   ON done.user_id=a.id AND done.book_id=b.id AND done.chapter_id=c.id
                 LEFT JOIN chapter_first_release_events f ON f.chapter_id=c.id
                 WHERE c.book_id=b.id AND c.visibility='public' AND NOT c.admin_hold
                   AND NOT c.is_deleted AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
             ) ch
             CROSS JOIN LATERAL (
                 SELECT coalesce(sum(rating::bigint),0)::bigint AS work_sum,
                        count(*)::bigint AS work_votes FROM user_book_star_ratings r
                 WHERE r.book_id=b.id AND r.rating_kind='work'
             ) ratings
             WHERE b.id=ANY($1::bigint[]) AND b.visibility='public'
               AND b.visibility_status='active' AND NOT b.admin_hold AND NOT b.is_deleted
               AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
               AND (b.access_level='basic' OR (b.access_level='adult' AND a.adult_enabled)
                    OR (b.access_level='pro_adult' AND EXISTS (
                        SELECT 1 FROM user_level_grants g WHERE g.user_id=a.id
                          AND g.level='pro_adult' AND g.is_active)))",
        )
        .bind(ids)
        .bind(digest.as_slice())
        .fetch_all(&mut *tx)
        .await
        .map_err(|_| SearchError::Unavailable)?;
        tx.commit().await.map_err(|_| SearchError::Unavailable)?;
        rows.into_iter()
            .map(|row| {
                let read = || -> Result<LibraryCardMeta, sqlx::Error> {
                    Ok(LibraryCardMeta {
                        book_id: row.try_get("id")?,
                        creator_name: row.try_get("public_name")?,
                        creator_handle: row.try_get("handle")?,
                        catalog_section: row.try_get("catalog_section")?,
                        project_status: row.try_get("project_status")?,
                        age: row.try_get("access_level")?,
                        published: row.try_get("published")?,
                        completed: row.try_get("completed")?,
                        new_chapters: row.try_get("new_chapters")?,
                        following: row.try_get("following")?,
                        work_sum: row.try_get("work_sum")?,
                        work_votes: row.try_get("work_votes")?,
                    })
                };
                let metadata = read().map_err(|_| SearchError::Unavailable)?;
                Ok((metadata.book_id, metadata))
            })
            .collect()
    }
}
