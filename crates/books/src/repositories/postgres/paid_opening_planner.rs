//! Bounded settings scan; one short trusted preparation per book.
use super::{
    paid_opening_settings::{lock_owned_book, resolve_locked_selection},
    PgAuthoring, PreparedPaidOpeningSlot,
};
use crate::services::authoring::AuthorError;

const PAGE_SIZE: i64 = 32;
const READY_SCAN_SIZE: i64 = 256;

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
                    o.claim_epoch,o.policy_invalidated_at,o.dispatch_at,r.chapter_id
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

    /// Bounded snapshot prefilter, never a permission to plan or execute.
    /// Scan at most 256 settings and attempt at most 32 Book transactions.
    pub async fn plan_ready_paid_opening_page(
        &self,
        after_book: i64,
    ) -> Result<PaidOpeningPlanPage, AuthorError> {
        if after_book < 0 {
            return Err(AuthorError::Invalid);
        }
        let rows: Vec<(i64, bool)> = sqlx::query_as(
            "WITH candidates AS MATERIALIZED (
                 SELECT * FROM book_paid_opening_settings
                 WHERE book_id>$1 ORDER BY book_id LIMIT $2
             )
             SELECT s.book_id,COALESCE(
                 b.owner_user_id=s.owner_user_id AND u.account_state='active'
                 AND b.visibility='public' AND b.visibility_status='active'
                 AND NOT b.admin_hold AND NOT b.is_deleted
                 AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
                 AND s.ownership_revision=(SELECT COALESCE(MAX(e.id)+1,1)
                     FROM book_owner_transfer_events e WHERE e.book_id=s.book_id)
                 AND ((s.mode='override' AND s.cadence_enabled AND s.configured_cap<>0)
                   OR (s.mode='inherit' AND a.enabled AND a.configured_cap<>0))
                 AND NOT EXISTS (
                     SELECT 1 FROM book_paid_opening_execution_caps cap
                     JOIN book_paid_opening_authorizations auth
                       ON auth.book_id=cap.book_id AND auth.id=cap.authorization_id
                     WHERE cap.book_id=s.book_id AND cap.policy_revision=auth.id
                       AND auth.owner_user_id=s.owner_user_id
                       AND auth.ownership_revision=s.ownership_revision
                       AND auth.selection_revision=s.revision
                       AND auth.account_revision IS NOT DISTINCT FROM
                           CASE WHEN s.mode='inherit' THEN a.revision ELSE NULL END
                       AND (cap.remaining_openings=0 OR (cap.enabled AND EXISTS (
                           SELECT 1 FROM book_paid_free_opening_slots o
                           WHERE o.book_id=s.book_id AND o.policy_revision=auth.id
                             AND o.closed_at IS NULL AND o.policy_invalidated_at IS NULL)))
                 ),false) AS ready
             FROM candidates s JOIN books b ON b.id=s.book_id
             LEFT JOIN users u ON u.id=b.owner_user_id
             LEFT JOIN author_paid_opening_defaults a ON a.user_id=s.owner_user_id
                 AND s.mode='inherit'
             ORDER BY s.book_id",
        )
        .bind(after_book)
        .bind(READY_SCAN_SIZE)
        .fetch_all(&self.pool)
        .await
        .map_err(|_| AuthorError::Unavailable)?;
        let mut more = rows.len() == READY_SCAN_SIZE as usize;
        let mut entries: Vec<PaidOpeningPlanEntry> = Vec::with_capacity(rows.len());
        let mut attempts = 0;
        for (book_id, ready) in rows {
            if ready && attempts == PAGE_SIZE {
                // Never advance beyond an unprocessed ready candidate.
                more = true;
                break;
            }
            let outcome = if ready {
                attempts += 1;
                match self.plan_configured_book(book_id).await {
                    Ok(Some(slot)) => PaidOpeningPlanOutcome::Prepared(slot),
                    Ok(None) => PaidOpeningPlanOutcome::Skipped,
                    Err(error) => PaidOpeningPlanOutcome::Failed(error),
                }
            } else {
                PaidOpeningPlanOutcome::Skipped
            };
            entries.push(PaidOpeningPlanEntry { book_id, outcome });
        }
        let next_after = if more {
            entries.last().map_or(0, |entry| entry.book_id)
        } else {
            0
        };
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
