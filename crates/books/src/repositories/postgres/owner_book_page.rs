//! BOOK-UNIFY: owner metadata only, never chapter bodies or object keys.
use super::PgAuthoring;
use crate::services::authoring::AuthorError;
use sqlx::Row;

#[derive(Debug, PartialEq, Eq)]
pub struct OwnerBookView {
    pub title: String,
    pub description: String,
    pub author_name: String,
    pub original_title: String,
    pub language: String,
    pub genres: Vec<String>,
    pub access_level: String,
    pub registration: String,
    pub rejection_reason: Option<String>,
    pub visibility: String,
    pub visibility_status: String,
    pub lifecycle: String,
    pub held: bool,
    pub order_revision: i64,
}

impl OwnerBookView {
    pub fn can_manage(&self) -> bool {
        !self.held
            && self.visibility_status != "blocked"
            && !matches!(
                self.lifecycle.as_str(),
                "pending_deletion" | "ordinary_deleted"
            )
    }
}

impl PgAuthoring {
    /// Resolve actual ownership and the live session in the metadata query.
    /// The ordinary-deleted and held owner can inspect status, not content.
    /// Hard/legal deletion remains indistinguishable from a missing book.
    pub async fn owner_book_view(
        &self,
        actor: i64,
        book_id: i64,
        digest: &[u8; 32],
    ) -> Result<Option<OwnerBookView>, AuthorError> {
        self.book_view(actor, book_id, digest, false).await
    }

    /// Closed workspace metadata for an active Book collaborator. No owner
    /// moderation reason, held/deleted book, age-gate bypass or reader grant.
    pub async fn participant_book_view(
        &self,
        actor: i64,
        book_id: i64,
        digest: &[u8; 32],
    ) -> Result<Option<OwnerBookView>, AuthorError> {
        self.book_view(actor, book_id, digest, true).await
    }

    async fn book_view(
        &self,
        actor: i64,
        book_id: i64,
        digest: &[u8; 32],
        participant: bool,
    ) -> Result<Option<OwnerBookView>, AuthorError> {
        if actor <= 0 || book_id <= 0 {
            return Ok(None);
        }
        let row = sqlx::query(
            "SELECT b.title,
                    CASE WHEN b.admin_hold OR b.visibility_status='blocked' OR b.lifecycle_status IN
                        ('pending_deletion','ordinary_deleted') THEN ''
                        ELSE b.description END AS description,
                    b.author_name,b.original_title,b.target_language,b.genres,
                    b.access_level,b.visibility,b.visibility_status,b.lifecycle_status,
                    b.admin_hold,b.chapter_display_order_revision,
                    CASE WHEN b.registration_approval_decision_id IS NOT NULL THEN 'approved'
                         WHEN b.visibility_status='pending_moderation' THEN 'pending'
                         WHEN d.outcome='rejected' THEN 'rejected'
                         WHEN b.registration_requires_review THEN 'pending'
                         ELSE 'not_required' END AS registration,
                    CASE WHEN NOT $4::boolean AND b.registration_approval_decision_id IS NULL
                         AND d.outcome='rejected' THEN d.reason ELSE NULL END AS reason
             FROM books b
             JOIN users u ON u.id=$2 AND u.account_state='active'
             JOIN sessions sess ON sess.user_id=u.id AND sess.token_hash=$3
                AND sess.revoked_at IS NULL AND sess.expires_at>now()
             LEFT JOIN LATERAL (
                 SELECT outcome,reason FROM book_registration_decisions
                 WHERE book_id=b.id ORDER BY id DESC LIMIT 1
             ) d ON true
             WHERE b.id=$1 AND NOT b.is_deleted
               AND ((NOT $4::boolean AND b.owner_user_id=$2)
                 OR ($4::boolean AND b.owner_user_id IS DISTINCT FROM $2
                     AND NOT b.admin_hold AND b.visibility_status<>'blocked'
                     AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
                     AND (b.visibility<>'public' OR b.visibility_status<>'active')
                     AND EXISTS (SELECT 1 FROM book_members m
                       WHERE m.book_id=b.id AND m.user_id=$2 AND m.is_active
                         AND m.role IN ('translator','moderator'))))",
        )
        .bind(book_id)
        .bind(actor)
        .bind(digest.as_slice())
        .bind(participant)
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        row.map(|r| {
            let map = |_| AuthorError::Unavailable;
            Ok(OwnerBookView {
                title: r.try_get("title").map_err(map)?,
                description: r.try_get("description").map_err(map)?,
                author_name: r.try_get("author_name").map_err(map)?,
                original_title: r.try_get("original_title").map_err(map)?,
                language: r.try_get("target_language").map_err(map)?,
                genres: r.try_get("genres").map_err(map)?,
                access_level: r.try_get("access_level").map_err(map)?,
                registration: r.try_get("registration").map_err(map)?,
                rejection_reason: r.try_get("reason").map_err(map)?,
                visibility: r.try_get("visibility").map_err(map)?,
                visibility_status: r.try_get("visibility_status").map_err(map)?,
                lifecycle: r.try_get("lifecycle_status").map_err(map)?,
                held: r.try_get("admin_hold").map_err(map)?,
                order_revision: r.try_get("chapter_display_order_revision").map_err(map)?,
            })
        })
        .transpose()
    }
}
