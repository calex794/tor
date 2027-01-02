//! BR-060: owner-only ordinary Book deletion, never physical/privileged erasure.
use super::PgAuthoring;
use crate::services::authoring::AuthorError;
use sqlx::Row;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrdinaryDeletionView {
    pub title: String,
    pub status: String,
    pub revision: i64,
    pub moderator_approved: bool,
    pub cancel_available: bool,
}

impl PgAuthoring {
    /// Metadata is owner scoped; active translators and book moderators may not
    /// initiate, withdraw or complete deletion, regardless of their edit privileges.
    pub async fn ordinary_deletion_view(
        &self,
        actor: i64,
        book_id: i64,
    ) -> Result<Option<OrdinaryDeletionView>, AuthorError> {
        if actor <= 0 || book_id <= 0 {
            return Ok(None);
        }
        let row = sqlx::query(
            "SELECT b.title,b.lifecycle_status,b.lifecycle_revision,
               EXISTS(
                 SELECT 1 FROM book_ordinary_deletion_decisions d
                 WHERE d.book_id=b.id AND d.request_revision=b.lifecycle_revision
                   AND d.decision='approve' AND b.lifecycle_status='pending_deletion'
               ) AS moderator_approved,
               (b.lifecycle_status='pending_deletion' AND EXISTS (
                 SELECT 1 FROM book_ordinary_deletion_requests r
                 WHERE r.book_id=b.id AND r.request_revision=b.lifecycle_revision
                   AND r.owner_user_id=$1
                   AND NOT EXISTS (
                     SELECT 1 FROM book_ordinary_deletion_decisions d
                     WHERE d.book_id=r.book_id AND d.request_revision=r.request_revision
                   )
                   AND NOT EXISTS (
                     SELECT 1 FROM book_ordinary_deletion_cancellations w
                     WHERE w.book_id=r.book_id AND w.request_revision=r.request_revision
                   )
               )) AS cancel_available
             FROM books b JOIN users u ON u.id=$1 AND u.account_state='active'
             JOIN book_members m ON m.book_id=b.id AND m.user_id=$1
                 AND m.role='owner' AND m.is_active
             WHERE b.id=$2 AND b.owner_user_id=$1
               AND NOT b.is_deleted
               AND (b.lifecycle_status='pending_deletion'
                    OR (b.visibility_status='active' AND NOT b.admin_hold))",
        )
        .bind(actor)
        .bind(book_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        row.map(|r| {
            Ok(OrdinaryDeletionView {
                title: r.try_get("title").map_err(|_| AuthorError::Unavailable)?,
                status: r
                    .try_get("lifecycle_status")
                    .map_err(|_| AuthorError::Unavailable)?,
                revision: r
                    .try_get("lifecycle_revision")
                    .map_err(|_| AuthorError::Unavailable)?,
                moderator_approved: r
                    .try_get("moderator_approved")
                    .map_err(|_| AuthorError::Unavailable)?,
                cancel_available: r
                    .try_get("cancel_available")
                    .map_err(|_| AuthorError::Unavailable)?,
            })
        })
        .transpose()
    }

    /// Called ONLY after the web password worker has verified the submitted
    /// password against expected_password_hash. The DB repeats identity,
    /// password-hash and active-session checks within this exact mutation.
    /// The first step deindexes a pending removal. Completion requires a
    /// distinct, immutable approval from a live site moderator.
    pub async fn advance_ordinary_deletion(
        &self,
        actor: i64,
        book_id: i64,
        expected_revision: i64,
        action: &str,
        session_digest: &[u8; 32],
        expected_password_hash: &str,
    ) -> Result<i64, AuthorError> {
        if actor <= 0
            || book_id <= 0
            || expected_revision <= 0
            || !matches!(action, "start" | "cancel")
            || !expected_password_hash.starts_with("$argon2id$")
        {
            return Err(AuthorError::Invalid);
        }
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        // Canonical owner, credential and session rows stay locked during
        // the Book transition; revoked/rotated sessions cannot win between
        // password check and committing deletion.
        let row = sqlx::query(
            "SELECT b.lifecycle_status,b.lifecycle_revision,b.visibility
             FROM books b
             JOIN users u ON u.id=$1 AND u.account_state='active'
                 AND u.password_hash=$4
             JOIN sessions s ON s.user_id=u.id AND s.token_hash=$3::bytea
                 AND s.revoked_at IS NULL AND s.expires_at>now()
             JOIN book_members m ON m.book_id=b.id AND m.user_id=$1
                 AND m.role='owner' AND m.is_active
             WHERE b.id=$2 AND b.owner_user_id=$1
               AND NOT b.is_deleted
               AND ($5='cancel' OR (b.visibility_status='active' AND NOT b.admin_hold))
             FOR UPDATE OF b FOR SHARE OF u,s,m",
        )
        .bind(actor)
        .bind(book_id)
        .bind(session_digest.as_slice())
        .bind(expected_password_hash)
        .bind(action)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?
        .ok_or(AuthorError::Missing)?;
        let before: String = row
            .try_get("lifecycle_status")
            .map_err(|_| AuthorError::Unavailable)?;
        let revision: i64 = row
            .try_get("lifecycle_revision")
            .map_err(|_| AuthorError::Unavailable)?;
        let previous_visibility: String = row
            .try_get("visibility")
            .map_err(|_| AuthorError::Unavailable)?;
        if revision != expected_revision {
            return Err(AuthorError::Conflict);
        }
        if action == "cancel" {
            if before != "pending_deletion" {
                return Err(AuthorError::Conflict);
            }
            // The same Book lock serializes reviewer approval/rejection and
            // owner withdrawal. An old request or decided request cannot win.
            let previous: Option<(String, String)> = sqlx::query_as(
                "SELECT r.previous_lifecycle_status,r.previous_visibility
                 FROM book_ordinary_deletion_requests r
                 WHERE r.book_id=$1 AND r.request_revision=$2 AND r.owner_user_id=$3
                   AND NOT EXISTS (
                     SELECT 1 FROM book_ordinary_deletion_decisions d
                     WHERE d.book_id=r.book_id AND d.request_revision=r.request_revision
                   )
                   AND NOT EXISTS (
                     SELECT 1 FROM book_ordinary_deletion_cancellations w
                     WHERE w.book_id=r.book_id AND w.request_revision=r.request_revision
                   )",
            )
            .bind(book_id)
            .bind(revision)
            .bind(actor)
            .fetch_optional(&mut *tx)
            .await
            .map_err(|_| AuthorError::Unavailable)?;
            let (prior_status, prior_visibility) = previous.ok_or(AuthorError::Conflict)?;
            let next_revision = revision.checked_add(1).ok_or(AuthorError::Conflict)?;
            sqlx::query(
                "INSERT INTO book_ordinary_deletion_cancellations
                   (book_id,request_revision,owner_user_id,next_revision)
                 VALUES($1,$2,$3,$4)",
            )
            .bind(book_id)
            .bind(revision)
            .bind(actor)
            .bind(next_revision)
            .execute(&mut *tx)
            .await
            .map_err(|_| AuthorError::Unavailable)?;
            // Restore only the request's former publication/lifecycle facts.
            // Never clear a visibility restriction, hold or age tier, or
            // delete an archive snapshot belonging to the withdrawn request.
            let changed = sqlx::query(
                "UPDATE books SET lifecycle_status=$2,lifecycle_revision=$3,
                        visibility=$4,ordinary_deleted_at=NULL
                 WHERE id=$1 AND lifecycle_status='pending_deletion'
                   AND lifecycle_revision=$5 AND NOT is_deleted",
            )
            .bind(book_id)
            .bind(prior_status)
            .bind(next_revision)
            .bind(prior_visibility)
            .bind(revision)
            .execute(&mut *tx)
            .await
            .map_err(|_| AuthorError::Unavailable)?;
            if changed.rows_affected() != 1 {
                return Err(AuthorError::Conflict);
            }
            tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
            return Ok(next_revision);
        }
        // The owner can request removal, but only site moderation finalizes it.
        let next_state = match before.as_str() {
            "in_progress" | "completed" | "abandoned" | "on_hiatus" => "pending_deletion",
            _ => return Err(AuthorError::Conflict),
        };
        let next_revision = revision.checked_add(1).ok_or(AuthorError::Conflict)?;
        // Keep chapter records, immutable free version pins, paid purchase facts,
        // and reader progress intact. Draft visibility removes all public paths
        // without misusing moderation or hard/legal deletion flags.
        sqlx::query(
            "UPDATE books SET lifecycle_status=$2, lifecycle_revision=$3,
                visibility='draft',
                ordinary_deleted_at=CASE WHEN $2='ordinary_deleted'
                    THEN clock_timestamp() ELSE NULL END
             WHERE id=$1",
        )
        .bind(book_id)
        .bind(next_state)
        .bind(next_revision)
        .execute(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        sqlx::query(
            "INSERT INTO book_ordinary_deletion_events
             (book_id,actor_user_id,action,previous_status,next_status,
              previous_revision,next_revision)
             VALUES($1,$2,$3,$4,$5,$6,$7)",
        )
        .bind(book_id)
        .bind(actor)
        .bind(action)
        .bind(&before)
        .bind(next_state)
        .bind(revision)
        .bind(next_revision)
        .execute(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if action == "start" {
            sqlx::query(
                "INSERT INTO book_ordinary_deletion_requests
                 (book_id,request_revision,owner_user_id,
                  previous_lifecycle_status,previous_visibility)
                 VALUES($1,$2,$3,$4,$5)",
            )
            .bind(book_id)
            .bind(next_revision)
            .bind(actor)
            .bind(&before)
            .bind(&previous_visibility)
            .execute(&mut *tx)
            .await
            .map_err(|_| AuthorError::Unavailable)?;
            // Capture the free *published edition* while the owner still holds
            // the Book FOR UPDATE lock. Free V2 authors also take this lock,
            // so a concurrent edit cannot rewrite this archive snapshot.
            // Draft-only Books have no publicly acquired free archive.
            // This is a Book publication fact, not a per-Layer-user pin.
            sqlx::query(
                "INSERT INTO book_layer_free_archive_versions
                    (book_id,request_revision,chapter_id,version_id)
                 SELECT $1,$2,c.id,p.version_id
                 FROM chapters c
                 JOIN chapter_publications p ON p.chapter_id=c.id
                 JOIN chapter_versions v
                   ON v.id=p.version_id AND v.chapter_id=c.id
                 WHERE c.book_id=$1 AND $3='public'
                   AND c.visibility='public' AND c.access_level='free'
                   AND c.price_amount=0
                   AND NOT c.admin_hold AND NOT c.is_deleted
                   AND (c.reader_released_at IS NULL OR
                        c.reader_released_at<=clock_timestamp())",
            )
            .bind(book_id)
            .bind(next_revision)
            .bind(&previous_visibility)
            .execute(&mut *tx)
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        }
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(next_revision)
    }
}
