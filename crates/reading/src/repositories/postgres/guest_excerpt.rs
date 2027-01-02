//! Restricted current FREE guest text; never a full-body or provider grant.
use super::{map_db, positive_id, PgReader, ReadingError};
use crate::services::GuestChapterExcerpt;
use sqlx::Row;
use tor_contracts::guest_prefix::{excerpt_from_projection, GUEST_PREFIX_ALGORITHM};

impl PgReader {
    /// Resolve guest eligibility and the exact bounded projection in the
    /// same SQL statement. No full body, S3 reference, offsets, or digest is
    /// returned to the adapter. Missing/unsupported/corrupt projection is
    /// CTA-only. The SQL activation fence still prevents restricted policies.
    pub async fn guest_chapter_excerpt(
        &self,
        id: u64,
        session_digest: Option<&[u8; 32]>,
    ) -> Result<Option<GuestChapterExcerpt>, ReadingError> {
        self.guest_excerpt_in_scope(id, session_digest, false).await
    }

    /// The canonical pending route can use only the already bounded prefix.
    /// This does not activate login-preview or any storage grant.
    pub async fn pending_guest_chapter_excerpt(
        &self,
        id: u64,
    ) -> Result<Option<GuestChapterExcerpt>, ReadingError> {
        self.guest_excerpt_in_scope(id, None, true).await
    }

    async fn guest_excerpt_in_scope(
        &self,
        id: u64,
        session_digest: Option<&[u8; 32]>,
        pending_only: bool,
    ) -> Result<Option<GuestChapterExcerpt>, ReadingError> {
        let Ok(id) = i64::try_from(id) else {
            return Ok(None);
        };
        if id <= 0 {
            return Ok(None);
        }
        let row = sqlx::query(
            "SELECT b.id AS book_id,c.id AS chapter_id,p.version_id,
                    b.title AS book_title,c.title AS chapter_title,
                    b.guest_policy_revision,b.guest_preview_percent,
                    g.visible_scalar_count,g.prefix_text
             FROM chapters c
             JOIN books b ON b.id=c.book_id
             JOIN chapter_publications p ON p.chapter_id=c.id
             JOIN chapter_versions v ON v.chapter_id=c.id AND v.id=p.version_id
             LEFT JOIN chapter_version_guest_prefixes g
               ON g.chapter_id=c.id AND g.version_id=v.id
              AND g.algorithm_version=$3 AND g.projection_status='ready'
              AND (v.content_sha256 IS NULL OR v.content_sha256=g.source_sha256)
              AND g.visible_scalar_count BETWEEN 0 AND 50000
              AND octet_length(g.prefix_text)<=8000
              AND char_length(g.prefix_text)<=LEAST(
                    2000,g.visible_scalar_count/2,GREATEST(g.visible_scalar_count-1,0))
              AND g.prefix_sha256=sha256(convert_to(g.prefix_text,'UTF8'))
             WHERE c.id=$1 AND c.visibility='public' AND c.access_level='free'
               AND c.price_amount=0 AND NOT c.admin_hold AND NOT c.is_deleted
               AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
               AND b.visibility_status='active'
               AND (CASE WHEN $4::boolean THEN
                     $2::bytea IS NULL AND b.lifecycle_status='pending_deletion'
                     AND tor_book_direct_current_eligible(b.id,b.visibility,b.lifecycle_status,b.lifecycle_revision,b.owner_user_id)
                   ELSE b.visibility='public' AND b.lifecycle_status<>'ordinary_deleted'
                     AND NOT (b.lifecycle_status='pending_deletion' AND tor_book_direct_current_eligible(b.id,b.visibility,b.lifecycle_status,b.lifecycle_revision,b.owner_user_id))
                   END)
               AND NOT b.admin_hold AND NOT b.is_deleted
               AND auth_read_free_decision(
                    b.guest_read_mode,b.guest_open_through_chapter_no,
                    b.guest_preview_percent,b.guest_policy_revision,
                    c.chapter_no,b.access_level,$2::bytea
               )='guest_excerpt'",
        )
        .bind(id)
        .bind(session_digest.map(|digest| digest.as_slice()))
        .bind(GUEST_PREFIX_ALGORITHM)
        .bind(pending_only)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_db)?;
        let Some(row) = row else {
            return Ok(None);
        };
        let percent: i16 = row.try_get("guest_preview_percent").map_err(map_db)?;
        let percent = match percent {
            10 | 20 | 30 | 50 => u8::try_from(percent).map_err(|_| ReadingError::Unavailable)?,
            _ => return Err(ReadingError::Unavailable),
        };
        let prefix: Option<String> = row.try_get("prefix_text").map_err(map_db)?;
        let count: Option<i32> = row.try_get("visible_scalar_count").map_err(map_db)?;
        let text = match (prefix.as_deref(), count) {
            (Some(prefix), Some(count)) => usize::try_from(count)
                .ok()
                .and_then(|count| excerpt_from_projection(prefix, count, percent))
                .unwrap_or_default()
                .to_owned(),
            _ => String::new(),
        };
        Ok(Some(GuestChapterExcerpt {
            book_id: positive_id(row.try_get("book_id").map_err(map_db)?)?,
            chapter_id: positive_id(row.try_get("chapter_id").map_err(map_db)?)?,
            version_id: positive_id(row.try_get("version_id").map_err(map_db)?)?,
            policy_revision: row.try_get("guest_policy_revision").map_err(map_db)?,
            book_title: row.try_get("book_title").map_err(map_db)?,
            chapter_title: row.try_get("chapter_title").map_err(map_db)?,
            text,
        }))
    }
}
