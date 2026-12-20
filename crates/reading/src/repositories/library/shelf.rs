//! Bounded private shelf projection and manual preferences; no chapter grants.
use super::{LibraryError, PgLibrary, MAX_LIBRARY_LIMIT};
use crate::services::library::{
    shelf::{ShelfFilter, ShelfPage, ShelfPreference, ShelfState},
    SavedBook, SavedBookPage,
};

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
        let statement = concat!(
            "SELECT li.id,b.id,b.title,
                    (b.lifecycle_status='pending_deletion'),
                    (b.lifecycle_status='ordinary_deleted'),
                    li.reading_state,li.favorite
             FROM reader_library_items li
             JOIN books b ON b.id=li.book_id
             JOIN users u ON u.id=li.user_id AND u.account_state='active'
             WHERE li.user_id=$1 AND ($2::bigint IS NULL OR li.id<$2)
             ",
            shelf_eligibility!(),
            "
             AND ($4='' OR strpos(lower(b.title), lower($4))>0)
             AND ($5::text IS NULL OR li.reading_state=$5)
             AND (NOT $6 OR li.favorite)
             AND ($7::bytea IS NULL OR EXISTS (
                 SELECT 1 FROM sessions sess WHERE sess.user_id=u.id
                   AND sess.token_hash=$7 AND sess.revoked_at IS NULL
                   AND sess.expires_at>now()))
             ORDER BY li.id DESC LIMIT $3"
        );
        let query = sqlx::query_as::<_, ShelfRow>(statement)
            .bind(user_id)
            .bind(after)
            .bind(i64::from(limit) + 1)
            .bind(filter.term())
            .bind(filter.state().map(ShelfState::as_str))
            .bind(filter.favorite_only())
            .bind(session_digest.map(|digest| digest.as_slice()));
        let mut rows = if filter.is_active() {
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

    /// Update an existing bookmark only. No insert, completion, follow, like,
    /// free pin, paid entitlement or financial mutation is performed.
    pub async fn set_shelf_preference(
        &self,
        user_id: i64,
        session_digest: &[u8; 32],
        book_id: i64,
        preference: ShelfPreference,
    ) -> Result<(), LibraryError> {
        if user_id <= 0 || book_id <= 0 {
            return Err(LibraryError::Invalid);
        }
        let statement = concat!(
            "UPDATE reader_library_items li SET reading_state=$4,favorite=$5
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
            .fetch_optional(&self.pool)
            .await
            .map_err(|_| LibraryError::Unavailable)?;
        updated.map(|_| ()).ok_or(LibraryError::NotFound)
    }
}
