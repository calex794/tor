//! Metadata-only administrative access at the ordinary Book URL.
//! No owner impersonation, chapter content, purchase or object-storage rights.
use super::{moderation_books::ModerationBooksError, PgAccounts};

#[derive(Debug, PartialEq, Eq, sqlx::FromRow)]
pub struct AdminBookPreview {
    pub title: String,
    pub original_title: String,
    pub description: String,
    pub author_name: String,
    pub target_language: String,
    pub genres: Vec<String>,
    pub access_level: Option<String>,
    pub visibility: String,
    pub visibility_status: String,
    pub lifecycle_status: String,
    pub admin_hold: bool,
    pub registration_pending: bool,
    pub visibility_status_revision: i64,
    pub approved_cover_revision: Option<i64>,
}

impl PgAccounts {
    /// Every read independently proves a live administrator session in the
    /// same SQL snapshot. Hard/legal/ordinary deleted books remain absent.
    /// No actor ID or role is accepted from a client.
    pub async fn administrative_book_preview(
        &self,
        session: &[u8; 32],
        book: i64,
    ) -> Result<Option<AdminBookPreview>, ModerationBooksError> {
        if book <= 0 {
            return Ok(None);
        }
        sqlx::query_as(
            "SELECT b.title,b.original_title,b.description,b.author_name,
                    b.target_language,b.genres,b.access_level,b.visibility,
                    b.visibility_status,b.lifecycle_status,b.admin_hold,
                    (b.registration_requires_review
                      AND b.registration_approval_decision_id IS NULL
                      AND b.visibility_status='pending_moderation') AS registration_pending,
                    b.visibility_status_revision,
                    CASE WHEN v.job_id IS NOT NULL THEN c.revision END AS approved_cover_revision
             FROM books b
             LEFT JOIN book_cover_slots c ON c.book_id=b.id
                AND NOT c.is_withdrawn AND c.revision>0
             LEFT JOIN cover_variant_jobs j ON j.id=c.job_id AND j.book_id=b.id
                AND j.actor_user_id=b.owner_user_id AND j.status='done'
             LEFT JOIN cover_variants v ON v.job_id=j.id AND v.variant_name='card'
             WHERE b.id=$2 AND NOT b.is_deleted
               AND b.lifecycle_status<>'ordinary_deleted'
               AND EXISTS (
                   SELECT 1 FROM sessions s
                   JOIN users u ON u.id=s.user_id AND u.account_state='active'
                   JOIN account_roles r ON r.user_id=u.id AND r.is_active
                      AND r.role='administrator'
                   WHERE s.token_hash=$1 AND s.revoked_at IS NULL
                      AND s.expires_at>now()
               )",
        )
        .bind(session.as_slice())
        .bind(book)
        .fetch_optional(self.pool())
        .await
        .map_err(|_| ModerationBooksError::Unavailable)
    }
}
