//! Actor-owned completion history using existing C facts and current Book ACL.
use super::{LibraryError, PgLibrary};
use crate::services::library::history::{ReadingHistoryItem, ReadingHistoryPage};

const PAGE_SIZE: usize = 30;
type HistoryRow = (i64, String, i64, i32, String, String);

impl PgLibrary {
    pub async fn reading_history(
        &self,
        user_id: i64,
        digest: &[u8; 32],
        before: Option<i64>,
    ) -> Result<ReadingHistoryPage, LibraryError> {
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
        // The cursor is an existing chapter completion of this actor only.
        // Return current visible titles, never a protected or historical body.
        let mut rows = sqlx::query_as::<_, HistoryRow>(
            "SELECT b.id,b.title,c.id,c.chapter_no,c.title,
                    to_char(done.completed_at AT TIME ZONE 'Europe/Moscow','DD.MM.YYYY HH24:MI')
             FROM reader_chapter_completions done
             JOIN users u ON u.id=done.user_id AND u.account_state='active'
             JOIN books b ON b.id=done.book_id
             JOIN chapters c ON c.id=done.chapter_id AND c.book_id=b.id
             JOIN chapter_publications p ON p.chapter_id=c.id
             JOIN chapter_versions v ON v.id=p.version_id AND v.chapter_id=c.id
             WHERE done.user_id=$1
               AND EXISTS (SELECT 1 FROM sessions s WHERE s.user_id=u.id AND s.token_hash=$2
                   AND s.revoked_at IS NULL AND s.expires_at>now())
               AND b.visibility='public' AND b.visibility_status='active'
               AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
               AND NOT b.admin_hold AND NOT b.is_deleted
               AND (b.access_level='basic' OR (b.access_level='adult' AND u.adult_enabled)
                   OR (b.access_level='pro_adult' AND EXISTS (
                       SELECT 1 FROM user_level_grants g WHERE g.user_id=u.id
                         AND g.level='pro_adult' AND g.is_active)))
               AND c.visibility='public' AND NOT c.admin_hold AND NOT c.is_deleted
               AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
               AND ($3::bigint IS NULL OR (done.completed_at,done.chapter_id)<(
                   SELECT a.completed_at,a.chapter_id FROM reader_chapter_completions a
                   JOIN chapters ac ON ac.id=a.chapter_id AND ac.book_id=a.book_id
                   WHERE a.user_id=$1 AND a.chapter_id=$3))
             ORDER BY done.completed_at DESC,done.chapter_id DESC LIMIT 31",
        )
        .bind(user_id)
        .bind(digest.as_slice())
        .bind(before)
        .fetch_all(&mut *tx)
        .await
        .map_err(|_| LibraryError::Unavailable)?;
        tx.commit().await.map_err(|_| LibraryError::Unavailable)?;
        let more = rows.len() > PAGE_SIZE;
        rows.truncate(PAGE_SIZE);
        let items: Vec<_> = rows
            .into_iter()
            .map(
                |(book_id, book_title, chapter_id, chapter_no, chapter_title, completed_msk)| {
                    ReadingHistoryItem {
                        book_id,
                        book_title,
                        chapter_id,
                        chapter_no,
                        chapter_title,
                        completed_msk,
                    }
                },
            )
            .collect();
        let next_before = if more {
            items.last().map(|item| item.chapter_id)
        } else {
            None
        };
        Ok(ReadingHistoryPage { items, next_before })
    }
}
