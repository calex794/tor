//! Read the current draft blocker without claiming or enabling opening work.
use super::{
    book_guest_reading::lock_session,
    paid_opening_settings::{lock_owned_book, resolve_locked_selection},
    PgAuthoring,
};
use crate::services::{authoring::AuthorError, paid_opening_selection::EffectivePaidOpening};

#[derive(Clone, Copy, Debug, Eq, PartialEq, sqlx::FromRow)]
pub struct PaidOpeningDraftPause {
    pub chapter_id: i64,
    pub chapter_no: i32,
    pub target_unix: i64,
}

impl PgAuthoring {
    /// Owner-only snapshot of the first already reserved edition in the
    /// active overdue slot. No new selection, DB write or storage I/O.
    pub async fn owned_paid_opening_draft_pause(
        &self,
        digest: &[u8; 32],
        book: i64,
    ) -> Result<Option<PaidOpeningDraftPause>, AuthorError> {
        if book <= 0 {
            return Err(AuthorError::Invalid);
        }
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        let actor = lock_session(&mut tx, digest).await?;
        let ownership = lock_owned_book(&mut tx, book, actor).await?;
        let Some((stamp, _)) = resolve_locked_selection(&mut tx, book, actor, ownership)
            .await?
            .and_then(EffectivePaidOpening::execution_source)
        else {
            return Ok(None);
        };
        let pause = sqlx::query_as(
            "WITH next_slot AS (
                 SELECT s.book_id,s.policy_revision,s.target_at
                 FROM book_paid_opening_execution_caps cap
                 JOIN book_paid_opening_authorizations a
                   ON a.book_id=cap.book_id AND a.id=cap.authorization_id
                 JOIN books b ON b.id=a.book_id
                 JOIN book_paid_free_opening_slots s
                   ON s.book_id=a.book_id AND s.policy_revision=a.id
                 WHERE a.book_id=$1 AND a.owner_user_id=$2 AND a.ownership_revision=$3
                   AND a.selection_revision=$4 AND a.account_revision IS NOT DISTINCT FROM $5
                   AND b.visibility='public' AND b.visibility_status='active'
                   AND cap.policy_revision=a.id AND cap.enabled AND cap.remaining_openings<>0
                   AND s.closed_at IS NULL AND s.policy_invalidated_at IS NULL
                   AND s.verified_chapters<s.planned_chapters AND s.target_at<=clock_timestamp()
                 ORDER BY s.target_at LIMIT 1
             )
             SELECT c.id AS chapter_id,c.chapter_no,
                    extract(epoch FROM s.target_at)::bigint AS target_unix
             FROM next_slot s JOIN LATERAL (
                 SELECT p.chapter_id,p.expected_paid_version_id
                 FROM book_paid_opening_preparations p
                 WHERE p.book_id=s.book_id AND p.policy_revision=s.policy_revision
                   AND p.target_at=s.target_at AND NOT EXISTS (
                     SELECT 1 FROM book_paid_opening_transition_receipts r
                     WHERE r.free_version_id=p.reserved_free_version_id
                   )
                 ORDER BY p.reserved_free_version_id LIMIT 1
             ) p ON true
             JOIN chapters c ON c.id=p.chapter_id AND c.book_id=s.book_id
             JOIN chapter_publications pub ON pub.chapter_id=c.id
               AND pub.version_id=p.expected_paid_version_id
             WHERE c.access_level='paid' AND NOT c.admin_hold AND NOT c.is_deleted
               AND EXISTS (SELECT 1 FROM chapter_working_drafts d WHERE d.chapter_id=c.id)",
        )
        .bind(stamp.book_id)
        .bind(stamp.owner_id)
        .bind(stamp.ownership_revision)
        .bind(stamp.selection_revision)
        .bind(stamp.account_revision)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(pause)
    }
}
