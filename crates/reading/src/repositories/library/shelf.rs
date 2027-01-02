//! Bounded private shelf projection and manual preferences; no chapter grants.
use super::{LibraryError, PgLibrary, MAX_LIBRARY_LIMIT};
use crate::services::library::{
    shelf::{
        LibraryNavigationCounts, ShelfAge, ShelfFilter, ShelfOrder, ShelfPage, ShelfPreference,
        ShelfProgress, ShelfState,
    },
    SavedBook, SavedBookPage,
};

use sqlx::Row;

type ShelfRow = (i64, i64, String, bool, bool, Option<String>, bool);

// Share this exact eligibility predicate between the shelf read and preference
// mutation. Historical ordinary-deleted bookmarks are metadata, not rights.
macro_rules! shelf_eligibility {
    () => {
        "AND (b.visibility='public' OR b.lifecycle_status='pending_deletion'
    OR (b.lifecycle_status='ordinary_deleted' AND b.ordinary_deleted_at IS NOT NULL))
    AND b.visibility_status='active' AND NOT b.admin_hold AND NOT b.is_deleted
    AND (b.access_level='basic' OR (b.access_level='adult' AND u.adult_enabled)
      OR (b.access_level='pro_adult' AND EXISTS (
        SELECT 1 FROM user_level_grants g WHERE g.user_id=u.id
          AND g.level='pro_adult' AND g.is_active)))"
    };
}

impl PgLibrary {
    pub async fn list_shelf(
        &self,
        user_id: i64,
        session_digest: Option<&[u8; 32]>,
        limit: u16,
        after: Option<i64>,
        filter: &ShelfFilter,
    ) -> Result<ShelfPage, LibraryError> {
        if user_id <= 0
            || limit == 0
            || limit > MAX_LIBRARY_LIMIT
            || after.is_some_and(|cursor| cursor <= 0)
        {
            return Err(LibraryError::Invalid);
        }
        // Compose checked-in literals at compile time; every input is bound.
        macro_rules! shelf_statement {
            ($joins:literal, $cursor:expr, $order:literal) => {
                concat!(
                    "SELECT li.id,b.id,b.title,
                            (b.lifecycle_status='pending_deletion'),
                            (b.lifecycle_status='ordinary_deleted'),
                            li.reading_state,li.favorite
                     FROM reader_library_items li
                     JOIN books b ON b.id=li.book_id
                     JOIN users u ON u.id=li.user_id AND u.account_state='active'
                     ",
                    $joins,
                    " WHERE li.user_id=$1 ",
                    shelf_eligibility!(),
                    "
                     AND ($4='' OR strpos(lower(b.title), lower($4))>0)
                     AND ($5::text IS NULL OR li.reading_state=$5)
                     AND (NOT $6 OR li.favorite)
                     AND ($7::bytea IS NULL OR EXISTS (
                         SELECT 1 FROM sessions sess WHERE sess.user_id=u.id
                           AND sess.token_hash=$7 AND sess.revoked_at IS NULL
                           AND sess.expires_at>now()))
                     AND ($8::text IS NULL OR b.access_level=$8) ",
                    $cursor,
                    $order
                )
            };
        }
        let statement = match filter.order() {
            ShelfOrder::Title => shelf_statement!(
                "",
                concat!(
                    "AND ($2::bigint IS NULL OR (lower(b.title),li.id) > (
                        SELECT lower(b.title),li.id FROM reader_library_items li
                        JOIN books b ON b.id=li.book_id
                        JOIN users u ON u.id=li.user_id AND u.account_state='active'
                        WHERE li.user_id=$1 AND li.id=$2 ",
                    shelf_eligibility!(),
                    ")) "
                ),
                "ORDER BY lower(b.title),li.id LIMIT $3"
            ),
            ShelfOrder::Position => shelf_statement!(
                "LEFT JOIN reader_book_positions pos ON pos.user_id=li.user_id AND pos.book_id=b.id ",
                concat!(
                    "AND ($2::bigint IS NULL OR (COALESCE(pos.updated_at,'-infinity'::timestamptz),li.id) < (
                        SELECT COALESCE(pos.updated_at,'-infinity'::timestamptz),li.id
                        FROM reader_library_items li
                        JOIN books b ON b.id=li.book_id
                        JOIN users u ON u.id=li.user_id AND u.account_state='active'
                        LEFT JOIN reader_book_positions pos ON pos.user_id=li.user_id AND pos.book_id=b.id
                        WHERE li.user_id=$1 AND li.id=$2 ",
                    shelf_eligibility!(),
                    ")) "
                ),
                "ORDER BY COALESCE(pos.updated_at,'-infinity'::timestamptz) DESC,li.id DESC LIMIT $3"
            ),
            ShelfOrder::Oldest => shelf_statement!(
                "",
                "AND ($2::bigint IS NULL OR li.id>$2) ",
                "ORDER BY li.id ASC LIMIT $3"
            ),
            ShelfOrder::Newest => shelf_statement!(
                "",
                "AND ($2::bigint IS NULL OR li.id<$2) ",
                "ORDER BY li.id DESC LIMIT $3"
            ),
        };
        let query = sqlx::query_as::<_, ShelfRow>(statement)
            .bind(user_id)
            .bind(after)
            .bind(i64::from(limit) + 1)
            .bind(filter.term())
            .bind(filter.state().map(ShelfState::as_str))
            .bind(filter.favorite_only())
            .bind(session_digest.map(|digest| digest.as_slice()))
            .bind(filter.age().map(ShelfAge::as_str));
        let mut rows = if filter.is_active() || filter.order() != ShelfOrder::Newest {
            // Search/filters may scan the actor's own bookmarks. Bound work
            // server-side without changing the timeout of a pooled session.
            let mut tx = self
                .pool
                .begin()
                .await
                .map_err(|_| LibraryError::Unavailable)?;
            sqlx::query("SET LOCAL statement_timeout = '1500ms'")
                .execute(&mut *tx)
                .await
                .map_err(|_| LibraryError::Unavailable)?;
            let rows = query
                .fetch_all(&mut *tx)
                .await
                .map_err(|_| LibraryError::Unavailable)?;
            tx.commit().await.map_err(|_| LibraryError::Unavailable)?;
            rows
        } else {
            query
                .fetch_all(&self.pool)
                .await
                .map_err(|_| LibraryError::Unavailable)?
        };
        let has_more = rows.len() > usize::from(limit);
        rows.truncate(usize::from(limit));
        let mut items = Vec::with_capacity(rows.len());
        let mut preferences = std::collections::HashMap::with_capacity(rows.len());
        for (cursor_id, book_id, title, pending_deletion, ordinary_deleted, state, favorite) in rows
        {
            let state = state
                .as_deref()
                .map(ShelfState::parse)
                .transpose()
                .map_err(|_| LibraryError::Unavailable)?;
            items.push(SavedBook {
                cursor_id,
                book_id,
                title,
                pending_deletion,
                ordinary_deleted,
            });
            preferences.insert(book_id, ShelfPreference { state, favorite });
        }
        let next_cursor = if has_more {
            items.last().map(|item| item.cursor_id)
        } else {
            None
        };
        Ok(ShelfPage {
            books: SavedBookPage { items, next_cursor },
            preferences,
        })
    }

    /// One optional, actor-scoped summary for the sidebar. Reuse the shelf
    /// eligibility and canonical readable-purchase function; the remaining
    /// facts match all_library_books, reading_history and continue_reading.
    /// No row for a revoked session, no fake zero after a timeout.
    pub async fn navigation_counts(
        &self,
        user_id: i64,
        digest: &[u8; 32],
    ) -> Result<Option<LibraryNavigationCounts>, LibraryError> {
        if user_id <= 0 {
            return Err(LibraryError::Invalid);
        }
        let statement = concat!(
            "WITH actor AS MATERIALIZED (
                 SELECT u.id,u.adult_enabled FROM users u JOIN sessions s ON s.user_id=u.id
                 WHERE u.id=$1 AND u.account_state='active'
                   AND s.token_hash=$2::bytea AND s.revoked_at IS NULL AND s.expires_at>now()
             ), saved AS MATERIALIZED (
                 SELECT li.book_id,li.reading_state,li.favorite
                 FROM reader_library_items li JOIN actor u ON u.id=li.user_id
                 JOIN books b ON b.id=li.book_id WHERE TRUE ",
            shelf_eligibility!(),
            "
             ), positioned AS MATERIALIZED (
                 SELECT pos.book_id,pos.chapter_id,pos.version_id,c.access_level
                 FROM reader_book_positions pos JOIN actor u ON u.id=pos.user_id
                 JOIN chapters c ON c.id=pos.chapter_id AND c.book_id=pos.book_id
                 WHERE c.visibility='public' AND NOT c.admin_hold AND NOT c.is_deleted
                   AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
             ), completed AS MATERIALIZED (
                 SELECT done.book_id,done.chapter_id FROM reader_chapter_completions done
                 JOIN actor u ON u.id=done.user_id
                 JOIN chapters c ON c.id=done.chapter_id AND c.book_id=done.book_id
                 WHERE c.visibility='public' AND NOT c.admin_hold AND NOT c.is_deleted
                   AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
             ), purchased AS MATERIALIZED (
                 SELECT DISTINCT b.id AS book_id
                 FROM library_purchased_chapters l JOIN actor u ON u.id=l.user_id
                 JOIN tor_reader_purchases p ON p.id=l.purchase_id AND p.user_id=l.user_id
                   AND p.chapter_id=l.chapter_id AND p.original_version_id=l.active_version_id
                 JOIN chapters c ON c.id=l.chapter_id JOIN books b ON b.id=c.book_id
                 WHERE tor_purchase_version_readable($1,p.id,p.chapter_id,p.version_id) ",
            shelf_eligibility!(),
            "
             ), facts AS (
                 SELECT book_id,TRUE AS archive_allowed FROM saved
                 UNION ALL SELECT book_id,FALSE FROM positioned
                 UNION ALL SELECT book_id,FALSE FROM completed GROUP BY book_id
                 UNION ALL SELECT book_id,TRUE FROM purchased
             ), grouped AS (
                 SELECT book_id,bool_or(archive_allowed) AS archive_allowed
                 FROM facts GROUP BY book_id
             ), all_visible AS (
                 SELECT b.id FROM grouped g JOIN books b ON b.id=g.book_id CROSS JOIN actor u
                 WHERE ((b.visibility='public' AND b.lifecycle_status NOT IN
                         ('pending_deletion','ordinary_deleted'))
                     OR (g.archive_allowed AND (b.lifecycle_status='pending_deletion'
                         OR (b.lifecycle_status='ordinary_deleted'
                             AND b.ordinary_deleted_at IS NOT NULL)))) ",
            shelf_eligibility!(),
            "
             ), continuable AS (
                 SELECT pos.book_id FROM positioned pos CROSS JOIN actor u
                 JOIN books b ON b.id=pos.book_id
                 LEFT JOIN chapter_publications publication ON publication.chapter_id=pos.chapter_id
                 LEFT JOIN reader_saved_free_chapters pin ON pin.user_id=u.id
                   AND pin.chapter_id=pos.chapter_id AND pin.version_id=pos.version_id
                 JOIN chapter_versions edition ON edition.id=pos.version_id
                   AND edition.chapter_id=pos.chapter_id
                 WHERE pos.access_level='free'
                   AND ((b.visibility='public' AND b.lifecycle_status<>'ordinary_deleted'
                         AND publication.version_id IS NOT NULL)
                       OR (b.lifecycle_status='ordinary_deleted' AND b.ordinary_deleted_at IS NOT NULL
                           AND pin.version_id IS NOT NULL)) ",
            shelf_eligibility!(),
            "
             ), history AS (
                 SELECT done.chapter_id FROM completed done CROSS JOIN actor u
                 JOIN books b ON b.id=done.book_id
                 JOIN chapter_publications p ON p.chapter_id=done.chapter_id
                 JOIN chapter_versions v ON v.id=p.version_id AND v.chapter_id=done.chapter_id
                 WHERE b.visibility='public'
                   AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted') ",
            shelf_eligibility!(),
            "
             ), shelf_counts AS (
                 SELECT count(*)::bigint AS saved,
                     count(*) FILTER (WHERE reading_state='reading') AS reading,
                     count(*) FILTER (WHERE reading_state='planned') AS planned,
                     count(*) FILTER (WHERE reading_state='read') AS read,
                     count(*) FILTER (WHERE reading_state='paused') AS paused,
                     count(*) FILTER (WHERE reading_state='dropped') AS dropped,
                     count(*) FILTER (WHERE favorite) AS favorite FROM saved
             ), unread AS (
                 SELECT 1 FROM reader_followed_release_candidates release JOIN actor u ON u.id=release.user_id
                 WHERE NOT EXISTS (SELECT 1 FROM reader_follow_notification_reads reads
                     WHERE reads.user_id=release.user_id AND reads.chapter_id=release.chapter_id)
                 LIMIT 100
             )
             SELECT (SELECT count(*) FROM all_visible) AS all_books,
                    (SELECT count(*) FROM continuable) AS continuable,
                    shelf_counts.*,
                    (SELECT count(*) FROM unread) AS unread_updates,
                    (SELECT count(*) FROM history) AS history,
                    (SELECT count(*) FROM purchased) AS purchased
             FROM actor CROSS JOIN shelf_counts"
        );
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| LibraryError::Unavailable)?;
        sqlx::query("SET LOCAL statement_timeout = '150ms'")
            .execute(&mut *tx)
            .await
            .map_err(|_| LibraryError::Unavailable)?;
        let row = sqlx::query(statement)
            .bind(user_id)
            .bind(digest.as_slice())
            .fetch_optional(&mut *tx)
            .await
            .map_err(|_| LibraryError::Unavailable)?;
        tx.commit().await.map_err(|_| LibraryError::Unavailable)?;
        row.map(|row| {
            let count = |key: &str| {
                row.try_get::<i64, _>(key)
                    .map_err(|_| LibraryError::Unavailable)
            };
            Ok(LibraryNavigationCounts {
                all_books: count("all_books")?,
                continuable: count("continuable")?,
                saved: count("saved")?,
                reading: count("reading")?,
                planned: count("planned")?,
                read: count("read")?,
                paused: count("paused")?,
                dropped: count("dropped")?,
                favorite: count("favorite")?,
                unread_updates: count("unread_updates")?,
                history: count("history")?,
                purchased: count("purchased")?,
            })
        })
        .transpose()
    }

    /// Home backlog is the published, unfinished chapters in the actor's
    /// eligible saved books. This is not a follow notification count or grant.
    /// No row means the session is no longer live; query failures stay distinct
    /// from a genuine zero.
    pub async fn home_unread_chapters(
        &self,
        user_id: i64,
        digest: &[u8; 32],
    ) -> Result<Option<i64>, LibraryError> {
        if user_id <= 0 {
            return Err(LibraryError::Invalid);
        }
        let sql = concat!(
            "WITH actor AS MATERIALIZED (
                 SELECT u.id,u.adult_enabled FROM users u JOIN sessions s ON s.user_id=u.id
                 WHERE u.id=$1 AND u.account_state='active'
                   AND s.token_hash=$2::bytea AND s.revoked_at IS NULL AND s.expires_at>now()
             )
             SELECT (SELECT count(*) FROM reader_library_items li
                 JOIN books b ON b.id=li.book_id
                 JOIN chapters c ON c.book_id=b.id
                 JOIN chapter_publications p ON p.chapter_id=c.id
                 JOIN chapter_versions v ON v.id=p.version_id AND v.chapter_id=c.id
                 WHERE li.user_id=u.id AND b.visibility='public'
                   AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
                   ",
            shelf_eligibility!(),
            "
                   AND c.visibility='public' AND NOT c.admin_hold AND NOT c.is_deleted
                   AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
                   AND NOT EXISTS (SELECT 1 FROM reader_chapter_completions done
                       WHERE done.user_id=u.id AND done.book_id=b.id AND done.chapter_id=c.id))
             FROM actor u"
        );
        let mut tx = self.pool.begin().await.map_err(|_| LibraryError::Unavailable)?;
        sqlx::query("SET LOCAL statement_timeout = '150ms'")
            .execute(&mut *tx)
            .await
            .map_err(|_| LibraryError::Unavailable)?;
        let count = sqlx::query_scalar(sql)
            .bind(user_id)
            .bind(digest.as_slice())
            .fetch_optional(&mut *tx)
            .await
            .map_err(|_| LibraryError::Unavailable)?;
        tx.commit().await.map_err(|_| LibraryError::Unavailable)?;
        Ok(count)
    }

    /// Current-page progress only, with the same live shelf and session gates.
    /// No historical/withdrawn chapter counts or chapter bodies are returned.
    pub async fn shelf_progress(
        &self,
        user_id: i64,
        digest: &[u8; 32],
        book_ids: &[i64],
    ) -> Result<std::collections::HashMap<i64, ShelfProgress>, LibraryError> {
        if user_id <= 0 || book_ids.len() > usize::from(MAX_LIBRARY_LIMIT) {
            return Err(LibraryError::Invalid);
        }
        if book_ids.is_empty() {
            return Ok(std::collections::HashMap::new());
        }
        let sql = concat!(
            "SELECT b.id,counts.published,counts.completed
             FROM reader_library_items li
             JOIN books b ON b.id=li.book_id
             JOIN users u ON u.id=li.user_id AND u.account_state='active'
             CROSS JOIN LATERAL (
                 SELECT count(*)::bigint AS published,
                        count(done.chapter_id)::bigint AS completed
                 FROM chapters c
                 JOIN chapter_publications p ON p.chapter_id=c.id
                 JOIN chapter_versions v ON v.id=p.version_id AND v.chapter_id=c.id
                 LEFT JOIN reader_chapter_completions done
                   ON done.user_id=li.user_id AND done.book_id=b.id AND done.chapter_id=c.id
                 WHERE c.book_id=b.id AND c.visibility='public' AND NOT c.admin_hold
                   AND NOT c.is_deleted AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
             ) counts
             WHERE li.user_id=$1 AND b.id=ANY($2::bigint[])
               AND b.visibility='public'
               AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
               ",
            shelf_eligibility!(),
            "
               AND EXISTS (SELECT 1 FROM sessions sess WHERE sess.user_id=u.id
                 AND sess.token_hash=$3 AND sess.revoked_at IS NULL AND sess.expires_at>now())"
        );
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| LibraryError::Unavailable)?;
        sqlx::query("SET LOCAL statement_timeout = '750ms'")
            .execute(&mut *tx)
            .await
            .map_err(|_| LibraryError::Unavailable)?;
        let rows = sqlx::query_as::<_, (i64, i64, i64)>(sql)
            .bind(user_id)
            .bind(book_ids)
            .bind(digest.as_slice())
            .fetch_all(&mut *tx)
            .await
            .map_err(|_| LibraryError::Unavailable)?;
        tx.commit().await.map_err(|_| LibraryError::Unavailable)?;
        Ok(rows
            .into_iter()
            .map(|(id, published, completed)| {
                (
                    id,
                    ShelfProgress {
                        published,
                        completed,
                    },
                )
            })
            .collect())
    }

    /// Update an existing bookmark only. No insert, completion, follow, like,
    /// free pin, paid entitlement or financial mutation is performed.
    pub async fn set_shelf_preference(
        &self,
        user_id: i64,
        session_digest: &[u8; 32],
        book_id: i64,
        preference: ShelfPreference,
    ) -> Result<(), LibraryError> {
        self.set_shelf_fields(user_id, session_digest, book_id, preference, true)
            .await
    }

    pub async fn set_shelf_favorite(
        &self,
        user_id: i64,
        session_digest: &[u8; 32],
        book_id: i64,
        favorite: bool,
    ) -> Result<(), LibraryError> {
        self.set_shelf_fields(
            user_id,
            session_digest,
            book_id,
            ShelfPreference {
                state: None,
                favorite,
            },
            false,
        )
        .await
    }

    async fn set_shelf_fields(
        &self,
        user_id: i64,
        session_digest: &[u8; 32],
        book_id: i64,
        preference: ShelfPreference,
        update_state: bool,
    ) -> Result<(), LibraryError> {
        if user_id <= 0 || book_id <= 0 {
            return Err(LibraryError::Invalid);
        }
        let statement = concat!(
            "UPDATE reader_library_items li
             SET reading_state=CASE WHEN $6 THEN $4 ELSE li.reading_state END,favorite=$5
             FROM books b, users u
             WHERE li.user_id=$1 AND li.book_id=$2 AND b.id=li.book_id
               AND u.id=li.user_id AND u.account_state='active'
               ",
            shelf_eligibility!(),
            "
               AND EXISTS (SELECT 1 FROM sessions sess WHERE sess.user_id=u.id
                 AND sess.token_hash=$3::bytea AND sess.revoked_at IS NULL
                 AND sess.expires_at>now())
             RETURNING li.book_id"
        );
        let updated: Option<i64> = sqlx::query_scalar(statement)
            .bind(user_id)
            .bind(book_id)
            .bind(session_digest.as_slice())
            .bind(preference.state.map(ShelfState::as_str))
            .bind(preference.favorite)
            .bind(update_state)
            .fetch_optional(&self.pool)
            .await
            .map_err(|_| LibraryError::Unavailable)?;
        updated.map(|_| ()).ok_or(LibraryError::NotFound)
    }
}
