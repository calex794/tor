//! ENOT-04: owner reapplication creates a new review request, never approval.
use super::{
    book_guest_reading::lock_session, chapter_price_defaults::lock_book_owner, PgAuthoring,
};
use crate::services::authoring::AuthorError;

impl PgAuthoring {
    pub async fn owner_registration_retry_revision(
        &self,
        actor: i64,
        book: i64,
    ) -> Result<Option<i64>, AuthorError> {
        if actor <= 0 || book <= 0 {
            return Ok(None);
        }
        sqlx::query_scalar(
            "SELECT b.visibility_status_revision FROM books b
             JOIN book_members m ON m.book_id=b.id AND m.user_id=b.owner_user_id
                AND m.role='owner' AND m.is_active
             JOIN book_registration_decisions d ON d.book_id=b.id
                AND d.resulting_visibility_revision=b.visibility_status_revision
                AND d.outcome='rejected'
             WHERE b.id=$1 AND b.owner_user_id=$2 AND b.visibility_status='hidden'
               AND b.registration_requires_review AND b.registration_approval_decision_id IS NULL
               AND NOT b.admin_hold AND NOT b.is_deleted
               AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')",
        )
        .bind(book)
        .bind(actor)
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| AuthorError::Unavailable)
    }

    /// The rejection must still be the current review, not a later hide/hold.
    /// The Book lock serializes resubmission with reviewer and owner actions.
    pub async fn resubmit_book_registration(
        &self,
        actor: i64,
        digest: &[u8; 32],
        book: i64,
        expected_revision: i64,
    ) -> Result<(), AuthorError> {
        if actor <= 0 || book <= 0 || expected_revision <= 0 {
            return Err(AuthorError::Invalid);
        }
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        if lock_session(&mut tx, digest).await? != actor {
            return Err(AuthorError::Forbidden);
        }
        lock_book_owner(&mut tx, actor, book).await?;
        let rejection_id: i64 = sqlx::query_scalar(
            "SELECT d.id FROM books b JOIN book_registration_decisions d ON d.book_id=b.id
                AND d.resulting_visibility_revision=b.visibility_status_revision
                AND d.outcome='rejected'
             WHERE b.id=$1 AND b.owner_user_id=$2
               AND b.visibility_status='hidden' AND b.visibility_status_revision=$3
               AND b.registration_requires_review AND b.registration_approval_decision_id IS NULL",
        )
        .bind(book)
        .bind(actor)
        .bind(expected_revision)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?
        .ok_or(AuthorError::Conflict)?;
        let rows = sqlx::query(
            "WITH next_request AS (
                 UPDATE books SET visibility_status='pending_moderation',
                      visibility_status_revision=visibility_status_revision+1,
                      registration_submission_revision=registration_submission_revision+1,
                      registration_resubmitted_at=clock_timestamp()
                 WHERE id=$1 AND owner_user_id=$2 AND visibility_status_revision=$3
                 RETURNING id,registration_submission_revision,visibility_status_revision,
                           registration_resubmitted_at
             )
             INSERT INTO book_registration_resubmissions
                (book_id,submission_revision,author_user_id,previous_rejection_id,
                 previous_visibility_revision,pending_visibility_revision,submitted_at)
             SELECT id,registration_submission_revision,$2,$4,$3,
                    visibility_status_revision,registration_resubmitted_at FROM next_request",
        )
        .bind(book)
        .bind(actor)
        .bind(expected_revision)
        .bind(rejection_id)
        .execute(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?
        .rows_affected();
        if rows != 1 {
            return Err(AuthorError::Conflict);
        }
        tx.commit().await.map_err(|_| AuthorError::Unavailable)
    }
}
