//! Owner-only schedule toggles: reuse S058's locked cadence replacement.
use super::{
    load_schedule, lock_session, replace_with_expected_revision, require_manager, PgAuthoring,
};
use crate::services::authoring::AuthorError;
use sqlx::FromRow;

pub const MAX_OWNER_SCHEDULE_BATCH: usize = 100;

#[derive(Debug, FromRow)]
pub struct OwnerScheduleRow {
    pub id: i64,
    pub title: String,
    pub revision: i64,
    pub enabled: bool,
    pub configured: bool,
}

impl PgAuthoring {
    /// One owner-scoped query, not one read transaction per book.
    pub async fn preview_owner_schedule_toggle(
        &self,
        actor: i64,
        ids: &[i64],
    ) -> Result<Vec<OwnerScheduleRow>, AuthorError> {
        if actor <= 0
            || ids.is_empty()
            || ids.len() > MAX_OWNER_SCHEDULE_BATCH
            || ids.iter().any(|id| *id <= 0)
        {
            return Err(AuthorError::Invalid);
        }
        sqlx::query_as::<_, OwnerScheduleRow>(
            "SELECT b.id,b.title,COALESCE(s.schedule_revision,0) AS revision,
                    COALESCE(s.enabled,false) AS enabled,
                    (s.schedule_revision IS NOT NULL AND EXISTS (
                        SELECT 1 FROM book_delayed_publication_slots sl WHERE sl.book_id=b.id
                    )) AS configured
             FROM unnest($2::BIGINT[]) WITH ORDINALITY AS wanted(id,ord)
             JOIN books b ON b.id=wanted.id
             LEFT JOIN book_delayed_publication_settings s ON s.book_id=b.id
             WHERE b.owner_user_id=$1 AND NOT b.admin_hold AND NOT b.is_deleted
               AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
               AND b.visibility_status<>'blocked'
               AND EXISTS (SELECT 1 FROM book_members m WHERE m.book_id=b.id
                   AND m.user_id=$1 AND m.is_active AND m.role='owner')
             ORDER BY wanted.ord",
        )
        .bind(actor)
        .bind(ids)
        .fetch_all(&self.pool)
        .await
        .map_err(|_| AuthorError::Unavailable)
    }

    /// Check the live session, lock the Book and membership, then recheck
    /// ownership, lifecycle and the exact reviewed schedule revision.
    /// No implicit configuration and no direct chapter release.
    pub async fn apply_owner_schedule_toggle(
        &self,
        actor: i64,
        digest: &[u8; 32],
        book: i64,
        expected_revision: i64,
        enabled: bool,
    ) -> Result<bool, AuthorError> {
        if actor <= 0 || book <= 0 || expected_revision <= 0 {
            return Err(AuthorError::Invalid);
        }
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        sqlx::query(
            "SELECT set_config('statement_timeout','750ms',true),
                    set_config('lock_timeout','100ms',true),
                    set_config('transaction_timeout','2s',true)",
        )
        .execute(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if lock_session(&mut tx, digest).await? != actor {
            return Err(AuthorError::Forbidden);
        }
        require_manager(&mut tx, actor, book, true).await?;
        let owner: Option<i64> = sqlx::query_scalar(
            "SELECT id FROM books WHERE id=$1 AND owner_user_id=$2
               AND NOT is_deleted AND NOT admin_hold
               AND lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
               AND visibility_status<>'blocked'
               AND EXISTS (SELECT 1 FROM book_members m WHERE m.book_id=books.id
                   AND m.user_id=$2 AND m.is_active AND m.role='owner')",
        )
        .bind(book)
        .bind(actor)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        owner.ok_or(AuthorError::Missing)?;
        let (current, _) = load_schedule(&mut tx, book).await?;
        if current.schedule_revision != expected_revision {
            return Err(AuthorError::Conflict);
        }
        if current.publication_times.is_empty() {
            return Err(AuthorError::Invalid);
        }
        if current.enabled == enabled {
            tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
            return Ok(false);
        }
        replace_with_expected_revision(
            &mut tx,
            actor,
            book,
            enabled,
            current.interval_days,
            &current.publication_times,
            Some(expected_revision),
        )
        .await?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(true)
    }
}
