//! Trusted keyset discovery and one-book slot planning; no runtime activation.
use super::{
    paid_opening_settings::{lock_owned_book, resolve_locked_selection},
    PgAuthoring, PreparedPaidOpeningSlot,
};
use crate::services::authoring::AuthorError;

const MAX_DISCOVERY_PAGE: i64 = 32;

impl PgAuthoring {
    /// Return candidate book IDs, not an authorization. The caller advances
    /// by the final ID and wraps only after exhausting the keyset.
    pub async fn discover_paid_opening_books(
        &self,
        after_book_id: i64,
        limit: i64,
    ) -> Result<Vec<i64>, AuthorError> {
        if after_book_id < 0 || !(1..=MAX_DISCOVERY_PAGE).contains(&limit) {
            return Err(AuthorError::Invalid);
        }
        sqlx::query_scalar(
            "SELECT s.book_id
             FROM book_paid_opening_settings s
             JOIN books b ON b.id=s.book_id AND b.owner_user_id=s.owner_user_id
             JOIN users u ON u.id=b.owner_user_id AND u.account_state='active'
             LEFT JOIN author_paid_opening_defaults a ON a.user_id=u.id AND s.mode='inherit'
             WHERE s.book_id>$1 AND b.visibility='public' AND b.visibility_status='active'
               AND NOT b.admin_hold AND NOT b.is_deleted
               AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
               AND ((s.mode='override' AND s.cadence_enabled AND s.configured_cap<>0)
                 OR (s.mode='inherit' AND a.enabled AND a.configured_cap<>0))
               AND NOT EXISTS (
                 SELECT 1 FROM book_paid_opening_execution_caps c
                 WHERE c.book_id=b.id AND c.remaining_openings=0)
             ORDER BY s.book_id LIMIT $2",
        )
        .bind(after_book_id)
        .bind(limit)
        .fetch_all(&self.pool)
        .await
        .map_err(|_| AuthorError::Unavailable)
    }

    /// Recheck a discovered book under its live fences in a short independent
    /// transaction. Busy, hidden, paused, or missing books are not work.
    /// No chapter, receipt, lease or provider operation is performed.
    pub async fn plan_discovered_paid_opening_book(
        &self,
        book: i64,
    ) -> Result<Option<PreparedPaidOpeningSlot>, AuthorError> {
        if book <= 0 {
            return Err(AuthorError::Invalid);
        }
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        let owner: Option<i64> = sqlx::query_scalar(
            "SELECT owner_user_id FROM books WHERE id=$1
               AND owner_user_id IS NOT NULL AND visibility='public'
               AND visibility_status='active' AND NOT admin_hold AND NOT is_deleted
               AND lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
             FOR UPDATE SKIP LOCKED",
        )
        .bind(book)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        let Some(owner) = owner else {
            return Ok(None);
        };
        let ownership = lock_owned_book(&mut tx, book, owner).await?;
        let active: Option<i64> = sqlx::query_scalar(
            "SELECT id FROM users WHERE id=$1 AND account_state='active' FOR SHARE",
        )
        .bind(owner)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if active.is_none() {
            return Ok(None);
        }
        let Some(selection) = resolve_locked_selection(&mut tx, book, owner, ownership).await?
        else {
            return Ok(None);
        };
        if selection.execution_source().is_none() {
            return Ok(None);
        }
        let planned = Self::prepare_paid_opening_due_slot(&mut tx, selection).await?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(planned)
    }
}
