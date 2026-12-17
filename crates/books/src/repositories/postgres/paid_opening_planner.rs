//! Bounded settings scan; one short trusted preparation per book.
use super::{
    paid_opening_settings::{lock_owned_book, resolve_locked_selection},
    PgAuthoring, PreparedPaidOpeningSlot,
};
use crate::services::authoring::AuthorError;

const PAGE_SIZE: i64 = 32;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PaidOpeningPlanOutcome {
    Prepared(PreparedPaidOpeningSlot),
    /// Ineligible, exhausted or temporarily locked; revisit on the next sweep.
    Skipped,
    Failed(AuthorError),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PaidOpeningPlanEntry {
    pub book_id: i64,
    pub outcome: PaidOpeningPlanOutcome,
}

#[derive(Debug, Eq, PartialEq)]
pub struct PaidOpeningPlanPage {
    pub entries: Vec<PaidOpeningPlanEntry>,
    /// Zero means the sweep reached the end; otherwise resume strictly after it.
    pub next_after: i64,
}

impl PgAuthoring {
    /// Check the exact planner/claim/receipt schema without preparing a slot.
    pub async fn probe_paid_opening_worker(&self) -> Result<(), AuthorError> {
        sqlx::query(
            "SELECT s.book_id,s.revision,a.revision,p.id,c.remaining_openings,
                    o.claim_epoch,o.policy_invalidated_at,r.chapter_id
             FROM book_paid_opening_settings s
             LEFT JOIN author_paid_opening_defaults a ON a.user_id=s.owner_user_id
             LEFT JOIN book_paid_opening_authorizations p ON p.book_id=s.book_id
             LEFT JOIN book_paid_opening_execution_caps c ON c.book_id=s.book_id
             LEFT JOIN book_paid_free_opening_slots o ON o.book_id=s.book_id
             LEFT JOIN chapter_tariff_transition_receipts r ON false
             LIMIT 0",
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        Ok(())
    }

    /// Explicit orchestration only. Scans settings, not the entire catalog.
    /// No session fabrication, provider access, timer or chapter mutation.
    pub async fn plan_paid_opening_page(
        &self,
        after_book: i64,
    ) -> Result<PaidOpeningPlanPage, AuthorError> {
        if after_book < 0 {
            return Err(AuthorError::Invalid);
        }
        let ids: Vec<i64> = sqlx::query_scalar(
            "SELECT book_id FROM book_paid_opening_settings
             WHERE book_id>$1 ORDER BY book_id LIMIT $2",
        )
        .bind(after_book)
        .bind(PAGE_SIZE)
        .fetch_all(&self.pool)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        let next_after =
            if ids.len() == usize::try_from(PAGE_SIZE).expect("fixed positive page size") {
                ids.last().copied().unwrap_or(0)
            } else {
                0
            };
        let mut entries = Vec::with_capacity(ids.len());
        for book_id in ids {
            let outcome = match self.plan_configured_book(book_id).await {
                Ok(Some(slot)) => PaidOpeningPlanOutcome::Prepared(slot),
                Ok(None) => PaidOpeningPlanOutcome::Skipped,
                Err(error) => PaidOpeningPlanOutcome::Failed(error),
            };
            entries.push(PaidOpeningPlanEntry { book_id, outcome });
        }
        Ok(PaidOpeningPlanPage {
            entries,
            next_after,
        })
    }

    async fn plan_configured_book(
        &self,
        book: i64,
    ) -> Result<Option<PreparedPaidOpeningSlot>, AuthorError> {
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        // Do not wait behind an author edit or an inherited-policy update.
        sqlx::query("SET LOCAL lock_timeout = '1s'")
            .execute(&mut *tx)
            .await
            .map_err(|_| AuthorError::Unavailable)?;
        let owner: Option<i64> = sqlx::query_scalar(
            "SELECT owner_user_id FROM books WHERE id=$1
               AND owner_user_id IS NOT NULL
               AND visibility='public' AND visibility_status='active'
               AND NOT admin_hold AND NOT is_deleted
               AND lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
             FOR UPDATE SKIP LOCKED",
        )
        .bind(book)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        let Some(owner) = owner else {
            tx.rollback().await.map_err(|_| AuthorError::Unavailable)?;
            return Ok(None);
        };
        let active: Option<i64> = sqlx::query_scalar(
            "SELECT id FROM users WHERE id=$1 AND account_state='active' FOR SHARE",
        )
        .bind(owner)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        let slot = if active.is_some() {
            let ownership = lock_owned_book(&mut tx, book, owner).await?;
            match resolve_locked_selection(&mut tx, book, owner, ownership).await? {
                Some(settings) if settings.execution_source().is_some() => {
                    Self::prepare_paid_opening_due_slot(&mut tx, settings).await?
                }
                _ => None,
            }
        } else {
            None
        };
        tx.commit().await.map_err(|_| AuthorError::Unavailable)?;
        Ok(slot)
    }
}
