//! Actor-local union of direct library facts; no grant of reading rights.
use super::{LibraryError, PgLibrary};
use crate::services::library::all_books::{AllLibraryBook, AllLibraryBookPage};

type AllRow = (i64, String, bool, bool, bool, bool, bool, bool);

impl PgLibrary {
    pub async fn all_library_books(
        &self,
        user_id: i64,
        digest: &[u8; 32],
        before: Option<i64>,
    ) -> Result<AllLibraryBookPage, LibraryError> {
        if user_id <= 0 || before.is_some_and(|id| id <= 0) {
            return Err(LibraryError::Invalid);
        }
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| LibraryError::Unavailable)?;
        sqlx::query("SET LOCAL statement_timeout = '750ms'")
            .execute(&mut *tx)
            .await
            .map_err(|_| LibraryError::Unavailable)?;
        let mut rows = sqlx::query_as::<_, AllRow>(
            "WITH actor AS MATERIALIZED (
                 SELECT u.id,u.adult_enabled FROM users u
                 JOIN sessions s ON s.user_id=u.id AND s.token_hash=$2
                   AND s.revoked_at IS NULL AND s.expires_at>now()
                 WHERE u.id=$1 AND u.account_state='active'
             ), facts AS (
                 SELECT li.book_id,1 AS kind FROM reader_library_items li JOIN actor a ON a.id=li.user_id
                 WHERE ($3::bigint IS NULL OR li.book_id<$3)
                 UNION ALL
                 SELECT pos.book_id,2 FROM reader_book_positions pos JOIN actor a ON a.id=pos.user_id
                 JOIN chapters c ON c.id=pos.chapter_id AND c.book_id=pos.book_id
                 WHERE c.visibility='public' AND NOT c.admin_hold AND NOT c.is_deleted
                   AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
                   AND ($3::bigint IS NULL OR pos.book_id<$3)
                 UNION ALL
                 SELECT done.book_id,3 FROM reader_chapter_completions done JOIN actor a ON a.id=done.user_id
                 JOIN chapters c ON c.id=done.chapter_id AND c.book_id=done.book_id
                 WHERE c.visibility='public' AND NOT c.admin_hold AND NOT c.is_deleted
                   AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
                   AND ($3::bigint IS NULL OR done.book_id<$3)
                 GROUP BY done.book_id
                 UNION ALL
                 SELECT c.book_id,4 FROM library_purchased_chapters l JOIN actor a ON a.id=l.user_id
                 JOIN tor_reader_purchases p ON p.id=l.purchase_id AND p.user_id=l.user_id
                   AND p.chapter_id=l.chapter_id AND p.original_version_id=l.active_version_id
                 JOIN chapters c ON c.id=l.chapter_id
                 WHERE ($3::bigint IS NULL OR c.book_id<$3)
                   AND tor_purchase_version_readable($1,p.id,p.chapter_id,p.version_id)
                 GROUP BY c.book_id
             ), grouped AS (
                 SELECT book_id,bool_or(kind=1) AS saved,bool_or(kind=2) AS positioned,
                        bool_or(kind=3) AS completed,bool_or(kind=4) AS purchased
                 FROM facts GROUP BY book_id
             )
             SELECT b.id,b.title,g.saved,g.positioned,g.completed,g.purchased,
                    b.lifecycle_status='pending_deletion',b.lifecycle_status='ordinary_deleted'
             FROM grouped g JOIN books b ON b.id=g.book_id CROSS JOIN actor a
             WHERE b.visibility_status='active' AND NOT b.admin_hold AND NOT b.is_deleted
               AND (b.access_level='basic' OR (b.access_level='adult' AND a.adult_enabled)
                   OR (b.access_level='pro_adult' AND EXISTS (
                      SELECT 1 FROM user_level_grants ag WHERE ag.user_id=a.id
                        AND ag.level='pro_adult' AND ag.is_active)))
               AND ((b.visibility='public' AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted'))
                   OR ((g.saved OR g.purchased) AND
                        (b.lifecycle_status='pending_deletion' OR
                         (b.lifecycle_status='ordinary_deleted' AND b.ordinary_deleted_at IS NOT NULL))))
             ORDER BY b.id DESC LIMIT 31",
        )
        .bind(user_id)
        .bind(digest.as_slice())
        .bind(before)
        .fetch_all(&mut *tx)
        .await
        .map_err(|_| LibraryError::Unavailable)?;
        tx.commit().await.map_err(|_| LibraryError::Unavailable)?;
        let more = rows.len() > 30;
        rows.truncate(30);
        let items: Vec<_> = rows
            .into_iter()
            .map(
                |(
                    book_id,
                    title,
                    saved,
                    positioned,
                    completed,
                    purchased,
                    pending_deletion,
                    ordinary_deleted,
                )| {
                    AllLibraryBook {
                        book_id,
                        title,
                        saved,
                        positioned,
                        completed,
                        purchased,
                        pending_deletion,
                        ordinary_deleted,
                    }
                },
            )
            .collect();
        let next_before = if more {
            items.last().map(|item| item.book_id)
        } else {
            None
        };
        Ok(AllLibraryBookPage { items, next_before })
    }
}
