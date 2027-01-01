//! Metadata only, after the current administrator entitlement has been resolved.
use super::*;

pub struct AdminReaderChapter {
    pub id: i64,
    pub number: i32,
    pub title: String,
}

pub struct AdminReaderView {
    pub book_id: i64,
    pub book_title: String,
    pub chapter_number: i32,
    pub chapter_title: String,
    pub chapters: Vec<AdminReaderChapter>,
}

impl PgAdministratorReaderEntitlements {
    /// Recheck live A session and current B pointer before exposing even
    /// private titles. The bounded TOC uses the same book and order key.
    pub async fn current_reader_view(
        &self,
        actor: Actor,
        pinned: ChapterVersionRef,
        sealed_enabled: bool,
    ) -> Result<Option<AdminReaderView>, DeliveryError> {
        type ViewRow = (i64, String, i32, String, i64, i32, String);
        let rows: Vec<ViewRow> = sqlx::query_as(
            "WITH anchor AS (
                SELECT c.id,c.book_id,c.chapter_no,c.title,b.title AS book_title,
                       COALESCE(c.display_order_key,c.chapter_no::BIGINT * 4294967296) AS sort_key
                FROM chapters c JOIN books b ON b.id=c.book_id
                LEFT JOIN chapter_working_drafts d ON d.chapter_id=c.id
                LEFT JOIN chapter_publications p ON p.chapter_id=c.id
                JOIN chapter_versions v ON v.chapter_id=c.id
                  AND v.id=COALESCE(d.version_id,p.version_id)
                JOIN users u ON u.id=$2 AND u.account_state='active'
                JOIN sessions s ON s.user_id=u.id AND s.token_hash=$3
                  AND s.revoked_at IS NULL AND s.expires_at>now()
                JOIN account_roles r ON r.user_id=u.id
                  AND r.role='administrator' AND r.is_active
                WHERE c.id=$1 AND v.id=$4 LIMIT 1
             ), eligible AS NOT MATERIALIZED (
                SELECT n.id,n.chapter_no,n.title,
                       COALESCE(n.display_order_key,n.chapter_no::BIGINT * 4294967296) AS sort_key
                FROM chapters n JOIN anchor a ON n.book_id=a.book_id
                LEFT JOIN chapter_working_drafts d ON d.chapter_id=n.id
                LEFT JOIN chapter_publications p ON p.chapter_id=n.id
                JOIN chapter_versions v ON v.chapter_id=n.id
                  AND v.id=COALESCE(d.version_id,p.version_id)
                WHERE (v.storage_object_id IS NULL
                  AND (length(v.body_markdown) BETWEEN 1 AND 200000
                    OR EXISTS(SELECT 1 FROM free_chapter_storage_objects f
                       WHERE f.chapter_id=v.chapter_id AND f.version_id=v.id
                         AND f.sha256=v.content_sha256)))
                  OR ($5 AND n.access_level='paid' AND EXISTS(
                     SELECT 1 FROM storage_objects o WHERE o.id=v.storage_object_id
                       AND o.state='attached' AND o.object_kind='chapter' AND o.codec='gzip'))
             ), nearby AS (
                (SELECT n.id,n.chapter_no,n.title,n.sort_key FROM eligible n,anchor a
                 WHERE (n.sort_key,n.id)<(a.sort_key,a.id)
                 ORDER BY n.sort_key DESC,n.id DESC LIMIT 50)
                UNION ALL
                SELECT id,chapter_no,title,sort_key FROM anchor
                UNION ALL
                (SELECT n.id,n.chapter_no,n.title,n.sort_key FROM eligible n,anchor a
                 WHERE (n.sort_key,n.id)>(a.sort_key,a.id)
                 ORDER BY n.sort_key,n.id LIMIT 50)
             )
             SELECT a.book_id,a.book_title,a.chapter_no,a.title,n.id,n.chapter_no,n.title
             FROM anchor a CROSS JOIN nearby n ORDER BY n.sort_key,n.id",
        )
        .bind(pinned.chapter_id.get())
        .bind(actor.user_id.get())
        .bind(self.session_digest.as_slice())
        .bind(pinned.version_id.get())
        .bind(sealed_enabled)
        .fetch_all(&self.pool)
        .await
        .map_err(|_| DeliveryError::Unavailable)?;
        let Some((book_id, book_title, chapter_number, chapter_title, _, _, _)) = rows.first()
        else {
            return Ok(None);
        };
        Ok(Some(AdminReaderView {
            book_id: *book_id,
            book_title: book_title.clone(),
            chapter_number: *chapter_number,
            chapter_title: chapter_title.clone(),
            chapters: rows
                .into_iter()
                .map(|(_, _, _, _, id, number, title)| AdminReaderChapter { id, number, title })
                .collect(),
        }))
    }
}
