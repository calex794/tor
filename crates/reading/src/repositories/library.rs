//! Reader-owned PostgreSQL bookmarks. Saving a book is NOT a chapter entitlement.
#![forbid(unsafe_code)]

use crate::services::library::{
    LibraryError, SavedBook, SavedBookPage, SavedFreeChapter, SavedFreeChapterLink,
    SavedFreeChapterPage, MAX_LIBRARY_LIMIT,
};
use crate::services::progress::ReadingPlace;
use sqlx::{PgPool, Row};
mod add_book;
mod all_books;
mod history;
mod shelf;
mod toc_window;

#[derive(Clone)]
pub struct PgLibrary {
    pool: PgPool,
    flow_collection: bool,
}

impl PgLibrary {
    pub fn new(pool: PgPool) -> Self {
        Self {
            pool,
            flow_collection: false,
        }
    }

    #[must_use]
    pub fn with_flow_collection(mut self, enabled: bool) -> Self {
        self.flow_collection = enabled;
        self
    }

    pub async fn remove_book(&self, user_id: i64, book_id: i64) -> Result<(), LibraryError> {
        if user_id <= 0 || book_id <= 0 {
            return Err(LibraryError::Invalid);
        }
        // Lock a saved Book link first to serialize an in-flight add, then
        // remove only the reader's free pins. Purchased versions and financial
        // records are independent, and must remain untouched by unbookmarking.
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| LibraryError::Unavailable)?;
        crate::repositories::free_open_capture::lock_actor_book(&mut tx, user_id, book_id)
            .await
            .map_err(|_| LibraryError::Unavailable)?;
        let _locked: Option<i64> = sqlx::query_scalar(
            "SELECT id FROM reader_library_items \
             WHERE user_id=$1 AND book_id=$2 FOR UPDATE",
        )
        .bind(user_id)
        .bind(book_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| LibraryError::Unavailable)?;
        sqlx::query(
            "DELETE FROM reader_saved_free_chapters AS pins \
             USING chapters AS c \
             WHERE pins.chapter_id=c.id AND pins.user_id=$1 AND c.book_id=$2",
        )
        .bind(user_id)
        .bind(book_id)
        .execute(&mut *tx)
        .await
        .map_err(|_| LibraryError::Unavailable)?;
        sqlx::query("DELETE FROM reader_library_items WHERE user_id=$1 AND book_id=$2")
            .bind(user_id)
            .bind(book_id)
            .execute(&mut *tx)
            .await
            .map_err(|_| LibraryError::Unavailable)?;
        tx.commit().await.map_err(|_| LibraryError::Unavailable)?;
        Ok(())
    }

    // Keep the original bookmark-only projection independent of additive
    // preference fields. Historical FLOW acceptance and the existing JSON
    // API rely on this contract; the native V10 shelf has its own projection.
    pub async fn list_books(
        &self,
        user_id: i64,
        limit: u16,
        after: Option<i64>,
    ) -> Result<SavedBookPage, LibraryError> {
        if user_id <= 0
            || limit == 0
            || limit > MAX_LIBRARY_LIMIT
            || after.is_some_and(|cursor| cursor <= 0)
        {
            return Err(LibraryError::Invalid);
        }
        // The user_id comes from the verified session. This is a private
        // previously-saved Book list, not public discovery; pending_deletion
        // preserves the bookmark and shows its status without granting a chapter.
        // Held, blocked, hard-deleted and age-ineligible Books stay denied.
        // Purchases/text are not joined or selected.
        let rows = sqlx::query(
            "SELECT li.id AS cursor_id, b.id AS book_id, b.title, \
                    (b.lifecycle_status='pending_deletion') AS pending_deletion, \
                    (b.lifecycle_status='ordinary_deleted') AS ordinary_deleted \
             FROM reader_library_items AS li \
             JOIN books AS b ON b.id = li.book_id \
             JOIN users AS u ON u.id=li.user_id AND u.account_state='active' \
             WHERE li.user_id = $1 AND ($2::BIGINT IS NULL OR li.id < $2) \
               AND (b.visibility='public' OR b.lifecycle_status='pending_deletion' \
                    OR (b.lifecycle_status='ordinary_deleted' AND b.ordinary_deleted_at IS NOT NULL)) \
               AND b.visibility_status='active' AND NOT b.admin_hold AND NOT b.is_deleted \
               AND (b.access_level='basic' \
                    OR (b.access_level='adult' AND u.adult_enabled) \
                    OR (b.access_level='pro_adult' AND EXISTS ( \
                        SELECT 1 FROM user_level_grants AS g \
                        WHERE g.user_id=u.id AND g.level='pro_adult' AND g.is_active \
                    ))) \
             ORDER BY li.id DESC LIMIT $3",
        )
        .bind(user_id)
        .bind(after)
        .bind(i64::from(limit) + 1)
        .fetch_all(&self.pool)
        .await
        .map_err(|_| LibraryError::Unavailable)?;
        let mut items = rows
            .into_iter()
            .map(|row| {
                Ok(SavedBook {
                    cursor_id: row
                        .try_get("cursor_id")
                        .map_err(|_| LibraryError::Unavailable)?,
                    book_id: row
                        .try_get("book_id")
                        .map_err(|_| LibraryError::Unavailable)?,
                    title: row
                        .try_get("title")
                        .map_err(|_| LibraryError::Unavailable)?,
                    pending_deletion: row
                        .try_get("pending_deletion")
                        .map_err(|_| LibraryError::Unavailable)?,
                    ordinary_deleted: row
                        .try_get("ordinary_deleted")
                        .map_err(|_| LibraryError::Unavailable)?,
                })
            })
            .collect::<Result<Vec<_>, LibraryError>>()?;
        let has_more = items.len() > usize::from(limit);
        items.truncate(usize::from(limit));
        let next_cursor = if has_more {
            items.last().map(|item| item.cursor_id)
        } else {
            None
        };
        Ok(SavedBookPage { items, next_cursor })
    }
}

impl PgLibrary {
    /// Return ONLY the reader's immutable saved-free edition, never a
    /// current published edition inferred from a Book bookmark or read place.
    /// All account, age, administrative and legal gates live in the text query.
    /// Books with a valid direct chapter purchase but no separate bookmark.
    /// A bought edition is still checked against D's canonical live SQL gate:
    /// neither a past purchase nor a Book ID alone grants readable content.
    /// The cursor is the Book ID, independent of reader_library_items.id.
    pub async fn purchased_only_books(
        &self,
        user_id: i64,
        session_digest: &[u8; 32],
        limit: u16,
        after: Option<i64>,
    ) -> Result<crate::services::library::PurchasedOnlyBookPage, LibraryError> {
        self.purchased_book_page(user_id, session_digest, limit, after, true)
            .await
    }

    /// The acquisition tab includes bookmarked and unbookmarked purchases.
    pub async fn purchased_books(
        &self,
        user_id: i64,
        session_digest: &[u8; 32],
        limit: u16,
        after: Option<i64>,
    ) -> Result<crate::services::library::PurchasedOnlyBookPage, LibraryError> {
        self.purchased_book_page(user_id, session_digest, limit, after, false)
            .await
    }

    async fn purchased_book_page(
        &self,
        user_id: i64,
        session_digest: &[u8; 32],
        limit: u16,
        after: Option<i64>,
        only_unbookmarked: bool,
    ) -> Result<crate::services::library::PurchasedOnlyBookPage, LibraryError> {
        use crate::services::library::{PurchasedOnlyBook, PurchasedOnlyBookPage};
        if user_id <= 0
            || limit == 0
            || limit > MAX_LIBRARY_LIMIT
            || after.is_some_and(|cursor| cursor <= 0)
        {
            return Err(LibraryError::Invalid);
        }
        let rows = sqlx::query(
            "SELECT DISTINCT b.id AS book_id,b.title, \
                    (b.lifecycle_status='pending_deletion') AS pending_deletion, \
                    (b.lifecycle_status='ordinary_deleted') AS ordinary_deleted \
             FROM library_purchased_chapters AS l \
             JOIN tor_reader_purchases AS p \
               ON p.id=l.purchase_id AND p.user_id=l.user_id \
              AND p.chapter_id=l.chapter_id AND p.original_version_id=l.active_version_id \
             JOIN chapters AS c ON c.id=l.chapter_id \
             JOIN books AS b ON b.id=c.book_id \
             JOIN users AS viewer ON viewer.id=l.user_id AND viewer.account_state='active' \
             JOIN sessions AS active_session ON active_session.user_id=viewer.id \
               AND active_session.token_hash=$2::bytea \
               AND active_session.revoked_at IS NULL AND active_session.expires_at>now() \
             WHERE l.user_id=$1 AND ($3::BIGINT IS NULL OR b.id<$3) \
               AND (NOT $5::boolean OR NOT EXISTS (SELECT 1 FROM reader_library_items AS bookmark \
                   WHERE bookmark.user_id=$1 AND bookmark.book_id=b.id)) \
               AND (b.visibility='public' OR b.lifecycle_status='pending_deletion' \
                 OR (b.lifecycle_status='ordinary_deleted' AND b.ordinary_deleted_at IS NOT NULL)) \
               AND b.visibility_status='active' AND NOT b.admin_hold AND NOT b.is_deleted \
               AND (b.access_level='basic' \
                 OR (b.access_level='adult' AND viewer.adult_enabled) \
                 OR (b.access_level='pro_adult' AND EXISTS ( \
                     SELECT 1 FROM user_level_grants AS age_grant \
                     WHERE age_grant.user_id=viewer.id AND age_grant.level='pro_adult' \
                       AND age_grant.is_active))) \
               AND tor_purchase_version_readable($1,p.id,p.chapter_id,p.version_id) \
             ORDER BY b.id DESC LIMIT $4",
        )
        .bind(user_id)
        .bind(session_digest.as_slice())
        .bind(after)
        .bind(i64::from(limit) + 1)
        .bind(only_unbookmarked)
        .fetch_all(&self.pool)
        .await
        .map_err(|_| LibraryError::Unavailable)?;
        let mut items = rows
            .into_iter()
            .map(|row| {
                Ok(PurchasedOnlyBook {
                    book_id: row
                        .try_get("book_id")
                        .map_err(|_| LibraryError::Unavailable)?,
                    title: row
                        .try_get("title")
                        .map_err(|_| LibraryError::Unavailable)?,
                    pending_deletion: row
                        .try_get("pending_deletion")
                        .map_err(|_| LibraryError::Unavailable)?,
                    ordinary_deleted: row
                        .try_get("ordinary_deleted")
                        .map_err(|_| LibraryError::Unavailable)?,
                })
            })
            .collect::<Result<Vec<_>, LibraryError>>()?;
        let has_more = items.len() > usize::from(limit);
        items.truncate(usize::from(limit));
        let next_cursor = if has_more {
            items.last().map(|item| item.book_id)
        } else {
            None
        };
        Ok(PurchasedOnlyBookPage { items, next_cursor })
    }

    pub async fn pinned_free_chapter(
        &self,
        user_id: i64,
        chapter_id: i64,
        session_digest: &[u8; 32],
    ) -> Result<Option<SavedFreeChapter>, LibraryError> {
        if user_id <= 0 || chapter_id <= 0 {
            return Err(LibraryError::Invalid);
        }
        let row = sqlx::query(
            "SELECT b.id AS book_id, b.title AS book_title, \
                    c.id AS chapter_id, c.chapter_no, c.title AS chapter_title, \
                    saved.version_id, v.version_no, COALESCE(v.body_markdown,'') AS body_markdown, \
                    (b.lifecycle_status='ordinary_deleted') AS ordinary_deleted, \
                    progress.block_index AS saved_block_index, \
                    progress.char_offset AS saved_char_offset \
             FROM reader_saved_free_chapters AS saved \
             JOIN chapters AS c ON c.id=saved.chapter_id \
             JOIN books AS b ON b.id=c.book_id \
             JOIN users AS viewer ON viewer.id=saved.user_id AND viewer.account_state='active' \
             JOIN sessions AS active_session ON active_session.user_id=viewer.id \
               AND active_session.token_hash=$3::bytea AND active_session.revoked_at IS NULL \
               AND active_session.expires_at>now() \
             JOIN chapter_versions AS v ON v.chapter_id=c.id AND v.id=saved.version_id \
             LEFT JOIN reader_book_positions AS progress \
               ON progress.user_id=saved.user_id AND progress.book_id=b.id \
              AND progress.chapter_id=c.id AND progress.version_id=saved.version_id \
             WHERE saved.user_id=$1 AND saved.chapter_id=$2 \
               AND b.visibility_status='active' \
               AND (b.visibility='public' OR b.lifecycle_status='pending_deletion' \
                    OR (b.lifecycle_status='ordinary_deleted' AND b.ordinary_deleted_at IS NOT NULL)) \
               AND NOT b.admin_hold AND NOT b.is_deleted \
               AND NOT c.admin_hold AND NOT c.is_deleted \
               AND c.visibility='public' \
               AND (b.access_level='basic' \
                OR (b.access_level='adult' AND viewer.adult_enabled) \
                OR (b.access_level='pro_adult' AND EXISTS ( \
                    SELECT 1 FROM user_level_grants AS g \
                    WHERE g.user_id=viewer.id AND g.level='pro_adult' \
                      AND g.is_active)))",
        )
        .bind(user_id)
        .bind(chapter_id)
        .bind(session_digest.as_slice())
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| LibraryError::Unavailable)?;
        row.map(|r| {
            let saved_block: Option<i32> = r
                .try_get("saved_block_index")
                .map_err(|_| LibraryError::Unavailable)?;
            let saved_offset: Option<i32> = r
                .try_get("saved_char_offset")
                .map_err(|_| LibraryError::Unavailable)?;
            Ok(SavedFreeChapter {
                book_id: r
                    .try_get("book_id")
                    .map_err(|_| LibraryError::Unavailable)?,
                book_title: r
                    .try_get("book_title")
                    .map_err(|_| LibraryError::Unavailable)?,
                chapter_id: r
                    .try_get("chapter_id")
                    .map_err(|_| LibraryError::Unavailable)?,
                chapter_no: r
                    .try_get("chapter_no")
                    .map_err(|_| LibraryError::Unavailable)?,
                chapter_title: r
                    .try_get("chapter_title")
                    .map_err(|_| LibraryError::Unavailable)?,
                version_id: r
                    .try_get("version_id")
                    .map_err(|_| LibraryError::Unavailable)?,
                version_no: r
                    .try_get("version_no")
                    .map_err(|_| LibraryError::Unavailable)?,
                body_markdown: r
                    .try_get("body_markdown")
                    .map_err(|_| LibraryError::Unavailable)?,
                ordinary_deleted: r
                    .try_get("ordinary_deleted")
                    .map_err(|_| LibraryError::Unavailable)?,
                saved_place: saved_block
                    .zip(saved_offset)
                    .map(|(block_index, char_offset)| ReadingPlace {
                        block_index,
                        char_offset,
                    }),
            })
        })
        .transpose()
    }

    /// The private Book archive lists only editions the signed-in reader owns:
    /// historical saved free V1 and/or a separately purchased exact paid V1.
    /// One row per chapter; a paid purchase must never overwrite a free pin.
    /// D's canonical SQL policy is the sole authority for purchased links.
    /// No body, object key, or current public edition is selected.
    pub async fn saved_archive_chapters(
        &self,
        user_id: i64,
        book_id: i64,
        limit: u16,
        after: Option<i64>,
        session_digest: &[u8; 32],
    ) -> Result<crate::services::library::SavedArchivePage, LibraryError> {
        use crate::services::library::{
            SavedArchiveChapter, SavedArchivePage, SavedPurchasedEdition,
        };
        if user_id <= 0
            || book_id <= 0
            || limit == 0
            || limit > MAX_LIBRARY_LIMIT
            || after.is_some_and(|number| number <= 0)
        {
            return Err(LibraryError::Invalid);
        }
        let rows = sqlx::query(
            "WITH eligible_book AS MATERIALIZED ( \
                 SELECT b.id FROM books b \
                 JOIN users viewer ON viewer.id=$1 AND viewer.account_state='active' \
                 JOIN sessions s ON s.user_id=viewer.id \
                   AND s.token_hash=$5::bytea AND s.revoked_at IS NULL \
                   AND s.expires_at>now() \
                 WHERE b.id=$2 AND b.visibility_status='active' \
                   AND (b.visibility='public' OR b.lifecycle_status='pending_deletion' \
                        OR (b.lifecycle_status='ordinary_deleted' AND b.ordinary_deleted_at IS NOT NULL)) \
                   AND NOT b.admin_hold AND NOT b.is_deleted \
                   AND (b.access_level='basic' \
                        OR (b.access_level='adult' AND viewer.adult_enabled) \
                        OR (b.access_level='pro_adult' AND EXISTS ( \
                            SELECT 1 FROM user_level_grants g \
                            WHERE g.user_id=viewer.id AND g.level='pro_adult' AND g.is_active \
                        ))) \
             ) \
             SELECT c.id AS chapter_id, c.chapter_no, c.title AS chapter_title, \
                    free_version.version_no AS free_version_no, \
                    paid.id AS purchase_id, paid_version.version_no AS paid_version_no \
             FROM eligible_book b \
             JOIN chapters c ON c.book_id=b.id \
               AND c.chapter_no>COALESCE($3::BIGINT,0) \
             LEFT JOIN reader_saved_free_chapters f \
               ON f.user_id=$1 AND f.chapter_id=c.id \
              AND c.visibility='public' AND NOT c.admin_hold AND NOT c.is_deleted \
             LEFT JOIN chapter_versions free_version \
               ON free_version.chapter_id=f.chapter_id AND free_version.id=f.version_id \
             LEFT JOIN library_purchased_chapters l \
               ON l.user_id=$1 AND l.chapter_id=c.id \
             LEFT JOIN tor_reader_purchases paid \
               ON paid.id=l.purchase_id AND paid.user_id=l.user_id \
              AND paid.chapter_id=l.chapter_id AND paid.original_version_id=l.active_version_id \
              AND tor_purchase_version_readable($1,paid.id,paid.chapter_id,paid.version_id) \
             LEFT JOIN chapter_versions paid_version \
               ON paid_version.chapter_id=paid.chapter_id AND paid_version.id=paid.version_id \
             WHERE free_version.id IS NOT NULL OR paid.id IS NOT NULL \
             ORDER BY c.chapter_no, c.id LIMIT $4",
        )
        .bind(user_id)
        .bind(book_id)
        .bind(after)
        .bind(i64::from(limit) + 1)
        .bind(session_digest.as_slice())
        .fetch_all(&self.pool)
        .await
        .map_err(|_| LibraryError::Unavailable)?;
        let mut items = rows
            .into_iter()
            .map(|r| {
                let purchase_id: Option<i64> = r
                    .try_get("purchase_id")
                    .map_err(|_| LibraryError::Unavailable)?;
                let paid_version: Option<i32> = r
                    .try_get("paid_version_no")
                    .map_err(|_| LibraryError::Unavailable)?;
                Ok(SavedArchiveChapter {
                    chapter_id: r
                        .try_get("chapter_id")
                        .map_err(|_| LibraryError::Unavailable)?,
                    chapter_no: r
                        .try_get("chapter_no")
                        .map_err(|_| LibraryError::Unavailable)?,
                    chapter_title: r
                        .try_get("chapter_title")
                        .map_err(|_| LibraryError::Unavailable)?,
                    saved_free_version_no: r
                        .try_get("free_version_no")
                        .map_err(|_| LibraryError::Unavailable)?,
                    purchased: purchase_id
                        .zip(paid_version)
                        .map(|(purchase_id, version_no)| SavedPurchasedEdition {
                            purchase_id,
                            version_no,
                        }),
                })
            })
            .collect::<Result<Vec<_>, LibraryError>>()?;
        let has_more = items.len() > usize::from(limit);
        items.truncate(usize::from(limit));
        let next_cursor = if has_more {
            items.last().map(|item| i64::from(item.chapter_no))
        } else {
            None
        };
        Ok(SavedArchivePage { items, next_cursor })
    }

    /// Keyset by per-Book chapter number, never insertion ID: imported chapters
    /// can be created out of order. Bounded at 100 even for 10k saved chapters.
    /// No paid text/body or metadata from another reader is selected.
    pub async fn pinned_free_chapters(
        &self,
        user_id: i64,
        book_id: i64,
        limit: u16,
        after: Option<i64>,
        session_digest: &[u8; 32],
    ) -> Result<SavedFreeChapterPage, LibraryError> {
        if user_id <= 0
            || book_id <= 0
            || limit == 0
            || limit > MAX_LIBRARY_LIMIT
            || after.is_some_and(|id| id <= 0)
        {
            return Err(LibraryError::Invalid);
        }
        let rows = sqlx::query(
            "SELECT c.id AS chapter_id, c.chapter_no, c.title AS chapter_title, v.version_no \
             FROM reader_saved_free_chapters AS saved \
             JOIN chapters AS c ON c.id=saved.chapter_id \
             JOIN books AS b ON b.id=c.book_id \
             JOIN users AS viewer ON viewer.id=saved.user_id AND viewer.account_state='active' \
             JOIN sessions AS active_session ON active_session.user_id=viewer.id \
               AND active_session.token_hash=$5::bytea AND active_session.revoked_at IS NULL \
               AND active_session.expires_at>now() \
             JOIN chapter_versions AS v ON v.chapter_id=c.id AND v.id=saved.version_id \
             WHERE saved.user_id=$1 AND c.book_id=$2 \
               AND ($3::BIGINT IS NULL OR c.chapter_no::BIGINT>$3) \
               AND b.visibility_status='active' \
               AND (b.visibility='public' OR b.lifecycle_status='pending_deletion' \
                    OR (b.lifecycle_status='ordinary_deleted' AND b.ordinary_deleted_at IS NOT NULL)) \
               AND NOT b.admin_hold AND NOT b.is_deleted \
               AND NOT c.admin_hold AND NOT c.is_deleted \
               AND c.visibility='public' \
               AND (b.access_level='basic' \
                OR (b.access_level='adult' AND viewer.adult_enabled) \
                OR (b.access_level='pro_adult' AND EXISTS ( \
                    SELECT 1 FROM user_level_grants AS g \
                    WHERE g.user_id=viewer.id AND g.level='pro_adult' \
                      AND g.is_active))) \
             ORDER BY c.chapter_no, c.id LIMIT $4",
        )
        .bind(user_id)
        .bind(book_id)
        .bind(after)
        .bind(i64::from(limit) + 1)
        .bind(session_digest.as_slice())
        .fetch_all(&self.pool)
        .await
        .map_err(|_| LibraryError::Unavailable)?;
        let mut items = rows
            .into_iter()
            .map(|r| {
                Ok(SavedFreeChapterLink {
                    chapter_id: r
                        .try_get("chapter_id")
                        .map_err(|_| LibraryError::Unavailable)?,
                    chapter_no: r
                        .try_get("chapter_no")
                        .map_err(|_| LibraryError::Unavailable)?,
                    chapter_title: r
                        .try_get("chapter_title")
                        .map_err(|_| LibraryError::Unavailable)?,
                    version_no: r
                        .try_get("version_no")
                        .map_err(|_| LibraryError::Unavailable)?,
                })
            })
            .collect::<Result<Vec<_>, LibraryError>>()?;
        let has_more = items.len() > usize::from(limit);
        items.truncate(usize::from(limit));
        let next_cursor = has_more
            .then(|| items.last().map(|c| i64::from(c.chapter_no)))
            .flatten();
        Ok(SavedFreeChapterPage { items, next_cursor })
    }
}

/// The homepage needs only boolean states of its already authorized release
/// cards. Resolve the active account from the same statement as these private
/// reads, not from an untrusted browser-supplied account ID.
impl PgLibrary {
    pub async fn home_update_states(
        &self,
        digest: &[u8; 32],
        book_ids: &[i64],
    ) -> Result<Vec<(i64, bool, bool)>, LibraryError> {
        if book_ids.len() > 12 || book_ids.iter().any(|id| *id <= 0) {
            return Err(LibraryError::Invalid);
        }
        if book_ids.is_empty() {
            return Ok(Vec::new());
        }
        sqlx::query_as(
            "WITH actor AS MATERIALIZED (
               SELECT u.id FROM sessions s JOIN users u ON u.id=s.user_id
               WHERE s.token_hash=$2::bytea AND s.revoked_at IS NULL AND s.expires_at>now()
                 AND u.account_state='active'
             )
             SELECT scope.id,
               EXISTS(SELECT 1 FROM reader_book_positions p
                      WHERE p.user_id=actor.id AND p.book_id=scope.id),
               EXISTS(SELECT 1 FROM reader_library_items l
                      WHERE l.user_id=actor.id AND l.book_id=scope.id)
             FROM unnest($1::bigint[]) AS scope(id) CROSS JOIN actor",
        )
        .bind(book_ids)
        .bind(digest.as_slice())
        .fetch_all(&self.pool)
        .await
        .map_err(|_| LibraryError::Unavailable)
    }
}
