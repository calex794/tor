//! Explicit, owner-approved retirement of old independent deadlines.
//! A pending deadline may be cancelled; a claimed deadline is left alone.
//! No edition, publication pointer, purchase or reader gate is changed.
use super::super::book_display_order::owner_revision;
use super::{load_schedule, lock_session, PgAuthoring};
use crate::services::authoring::AuthorError;

impl PgAuthoring {
    pub async fn adopt_legacy_delayed_schedules(
        &self,
        actor: i64,
        digest: &[u8; 32],
        book: i64,
        expected_revision: i64,
        expected_count: i64,
    ) -> Result<(), AuthorError> {
        if expected_revision < 0 || expected_count <= 0 {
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
        owner_revision(&mut tx, actor, book, true).await?;
        let (schedule, _) = load_schedule(&mut tx, book).await?;
        if schedule.enabled || schedule.schedule_revision != expected_revision {
            return Err(AuthorError::Conflict);
        }
        // Lock in chapter order. Never cancel an already claimed release.
        let rows: Vec<(i64, String)> = sqlx::query_as(
            "SELECT chapter_id,status FROM chapter_scheduled_releases
             WHERE book_id=$1 AND status IN ('pending','claimed')
             ORDER BY chapter_id FOR UPDATE",
        )
        .bind(book)
        .fetch_all(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if i64::try_from(rows.len()).ok() != Some(expected_count)
            || rows.iter().any(|(_, status)| status != "pending")
        {
            return Err(AuthorError::Conflict);
        }
        let ids: Vec<_> = rows.into_iter().map(|(id, _)| id).collect();
        let changed = sqlx::query(
            "UPDATE chapter_scheduled_releases SET status='cancelled',
                    lease_until=NULL,updated_at=clock_timestamp()
             WHERE book_id=$1 AND chapter_id=ANY($2) AND status='pending'",
        )
        .bind(book)
        .bind(&ids)
        .execute(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        if changed.rows_affected() != expected_count as u64 {
            return Err(AuthorError::Conflict);
        }
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(())
    }
}
