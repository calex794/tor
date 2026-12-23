//! MOD-REG-01: registration approval is not a generic visibility edit.
//! Audit and the first approver stay server-private, never in public Book DTOs.
use super::{
    moderation_books::{current_moderator, ModerationBooksError},
    PgAccounts,
};
use sqlx::{Postgres, Row, Transaction};

// Registration alone permits an administrator to review their own Book.
// Lock the live role together with the user/session until the decision commits.
async fn registration_reviewer(
    tx: &mut Transaction<'_, Postgres>,
    session: &[u8; 32],
) -> Result<(i64, bool), ModerationBooksError> {
    sqlx::query_as(
        "SELECT u.id, r.role='administrator' FROM users u
         JOIN sessions s ON s.user_id=u.id
           AND s.token_hash=$1 AND s.revoked_at IS NULL AND s.expires_at > now()
         JOIN account_roles r ON r.user_id=u.id
           AND r.role IN ('moderator','administrator') AND r.is_active
         WHERE u.account_state='active'
         ORDER BY (r.role='administrator') DESC LIMIT 1
         FOR SHARE OF u,s,r",
    )
    .bind(session.as_slice())
    .fetch_optional(&mut **tx)
    .await
    .map_err(|_| ModerationBooksError::Unavailable)?
    .ok_or(ModerationBooksError::Denied)
}

fn can_review_registration(owner: Option<i64>, reviewer: i64, administrator: bool) -> bool {
    administrator || owner != Some(reviewer)
}

#[derive(Debug)]
pub struct RegistrationCandidate {
    pub book_id: i64,
    pub title: String,
    pub owner_user_id: Option<i64>,
    pub revision: i64,
    pub can_review: bool,
}

#[derive(Debug)]
pub struct PrivateRegistrationApproval {
    pub reviewer_user_id: i64,
    pub reviewer_name: String,
    pub approved_unix: i64,
}

impl PgAccounts {
    /// Bounded site-role-only queue, not the entire Book catalogue.
    pub async fn moderation_registration_queue(
        &self,
        session: &[u8; 32],
        before: Option<i64>,
    ) -> Result<Vec<RegistrationCandidate>, ModerationBooksError> {
        self.moderation_registration_queue_filtered(session, before, None)
            .await
    }

    /// Search is evaluated in PostgreSQL before keyset LIMIT 40, never on a
    /// clipped HTML result set. Site authorization remains inside the query tx.
    pub async fn moderation_registration_queue_filtered(
        &self,
        session: &[u8; 32],
        before: Option<i64>,
        search: Option<&str>,
    ) -> Result<Vec<RegistrationCandidate>, ModerationBooksError> {
        self.moderation_registration_queue_with_access_level(session, before, search, None)
            .await
    }

    /// Age rating is the Book's attested access_level, not the reader's age.
    /// Keep NULL legacy levels explicit instead of silently treating them as basic.
    pub async fn moderation_registration_queue_with_access_level(
        &self,
        session: &[u8; 32],
        before: Option<i64>,
        search: Option<&str>,
        access_level: Option<&str>,
    ) -> Result<Vec<RegistrationCandidate>, ModerationBooksError> {
        self.moderation_registration_queue_with_wait_age(
            session,
            before,
            search,
            access_level,
            None,
        )
        .await
    }

    /// Waiting time is based on creation of the initial registration request.
    /// The public Book access rating is a separate filter, never a time range.
    pub async fn moderation_registration_queue_with_wait_age(
        &self,
        session: &[u8; 32],
        before: Option<i64>,
        search: Option<&str>,
        access_level: Option<&str>,
        wait_age: Option<&str>,
    ) -> Result<Vec<RegistrationCandidate>, ModerationBooksError> {
        if before.is_some_and(|id| id <= 0)
            || search.is_some_and(|q| q.len() > 120 || q.contains('\0'))
            || access_level
                .is_some_and(|value| !matches!(value, "basic" | "adult" | "pro_adult" | "legacy"))
            || wait_age.is_some_and(|age| !matches!(age, "lt24" | "gte24" | "gte72"))
        {
            return Err(ModerationBooksError::Invalid);
        }
        let search = search.map(str::trim).filter(|q| !q.is_empty());
        let mut tx = self
            .pool()
            .begin()
            .await
            .map_err(|_| ModerationBooksError::Unavailable)?;
        let (reviewer, administrator) = registration_reviewer(&mut tx, session).await?;
        let rows = sqlx::query(
            "SELECT id,title,owner_user_id,visibility_status_revision
             FROM books
             WHERE registration_requires_review AND visibility_status='pending_moderation'
               AND registration_approval_decision_id IS NULL AND NOT is_deleted
               AND ($1::bigint IS NULL OR id<$1)
               AND ($2::text IS NULL OR id::text=$2
                    OR position(lower($2) in lower(title))>0)
               AND ($3::text IS NULL OR access_level=$3
                    OR ($3='legacy' AND access_level IS NULL))
               AND ($4::text IS NULL
                    OR ($4='lt24' AND COALESCE(registration_resubmitted_at,created_at) > now() - interval '24 hours')
                    OR ($4='gte24' AND COALESCE(registration_resubmitted_at,created_at) <= now() - interval '24 hours')
                    OR ($4='gte72' AND COALESCE(registration_resubmitted_at,created_at) <= now() - interval '72 hours'))
             ORDER BY id DESC LIMIT 40",
        )
        .bind(before)
        .bind(search)
        .bind(access_level)
        .bind(wait_age)
        .fetch_all(&mut *tx)
        .await
        .map_err(|_| ModerationBooksError::Unavailable)?;
        tx.commit()
            .await
            .map_err(|_| ModerationBooksError::Unavailable)?;
        rows.into_iter()
            .map(|r| {
                let owner_user_id: Option<i64> = r
                    .try_get("owner_user_id")
                    .map_err(|_| ModerationBooksError::Unavailable)?;
                Ok(RegistrationCandidate {
                    can_review: can_review_registration(owner_user_id, reviewer, administrator),
                    book_id: r
                        .try_get("id")
                        .map_err(|_| ModerationBooksError::Unavailable)?,
                    title: r
                        .try_get("title")
                        .map_err(|_| ModerationBooksError::Unavailable)?,
                    owner_user_id,
                    revision: r
                        .try_get("visibility_status_revision")
                        .map_err(|_| ModerationBooksError::Unavailable)?,
                })
            })
            .collect()
    }

    pub async fn moderation_registration_pending_count(
        &self,
        session: &[u8; 32],
    ) -> Result<i64, ModerationBooksError> {
        let mut tx = self
            .pool()
            .begin()
            .await
            .map_err(|_| ModerationBooksError::Unavailable)?;
        current_moderator(&mut tx, session).await?;
        let count: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM books
             WHERE registration_requires_review AND visibility_status='pending_moderation'
               AND registration_approval_decision_id IS NULL AND NOT is_deleted",
        )
        .fetch_one(&mut *tx)
        .await
        .map_err(|_| ModerationBooksError::Unavailable)?;
        tx.commit()
            .await
            .map_err(|_| ModerationBooksError::Unavailable)?;
        Ok(count)
    }

    /// Reviewer's site-role is re-checked under the same transaction as
    /// the Book CAS + immutable decision + legacy visibility event.
    pub async fn moderate_book_registration(
        &self,
        session: &[u8; 32],
        book_id: i64,
        expected_revision: i64,
        action: &str,
        reason: &str,
    ) -> Result<(), ModerationBooksError> {
        let reason = reason.trim();
        if book_id <= 0
            || expected_revision <= 0
            || !matches!(action, "approve" | "reject")
            || reason.len() > 2000
            || (action == "reject" && reason.is_empty())
        {
            return Err(ModerationBooksError::Invalid);
        }
        let mut tx = self
            .pool()
            .begin()
            .await
            .map_err(|_| ModerationBooksError::Unavailable)?;
        let (reviewer, administrator) = registration_reviewer(&mut tx, session).await?;
        let row = sqlx::query(
            "SELECT owner_user_id,visibility_status,visibility_status_revision,
                    registration_requires_review,registration_approval_decision_id,
                    admin_hold,is_deleted
             FROM books WHERE id=$1 FOR UPDATE",
        )
        .bind(book_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| ModerationBooksError::Unavailable)?
        .ok_or(ModerationBooksError::Missing)?;
        let owner: Option<i64> = row
            .try_get("owner_user_id")
            .map_err(|_| ModerationBooksError::Unavailable)?;
        if !can_review_registration(owner, reviewer, administrator) {
            return Err(ModerationBooksError::Denied);
        }
        let before: String = row
            .try_get("visibility_status")
            .map_err(|_| ModerationBooksError::Unavailable)?;
        let current_revision: i64 = row
            .try_get("visibility_status_revision")
            .map_err(|_| ModerationBooksError::Unavailable)?;
        let required: bool = row
            .try_get("registration_requires_review")
            .map_err(|_| ModerationBooksError::Unavailable)?;
        let approved: Option<i64> = row
            .try_get("registration_approval_decision_id")
            .map_err(|_| ModerationBooksError::Unavailable)?;
        let held: bool = row
            .try_get("admin_hold")
            .map_err(|_| ModerationBooksError::Unavailable)?;
        let deleted: bool = row
            .try_get("is_deleted")
            .map_err(|_| ModerationBooksError::Unavailable)?;
        if before != "pending_moderation"
            || current_revision != expected_revision
            || !required
            || approved.is_some()
            || held
            || deleted
        {
            return Err(ModerationBooksError::Stale);
        }
        let next = current_revision
            .checked_add(1)
            .ok_or(ModerationBooksError::Stale)?;
        let outcome = if action == "approve" {
            "approved"
        } else {
            "rejected"
        };
        let after = if action == "approve" {
            "active"
        } else {
            "hidden"
        };
        let decision_id: i64 = sqlx::query_scalar(
            "INSERT INTO book_registration_decisions
             (book_id,reviewer_user_id,outcome,expected_visibility_revision,
              resulting_visibility_revision,reason)
             VALUES($1,$2,$3,$4,$5,$6) RETURNING id",
        )
        .bind(book_id)
        .bind(reviewer)
        .bind(outcome)
        .bind(current_revision)
        .bind(next)
        .bind(if reason.is_empty() {
            None
        } else {
            Some(reason)
        })
        .fetch_one(&mut *tx)
        .await
        .map_err(|_| ModerationBooksError::Unavailable)?;
        sqlx::query(
            "UPDATE books SET visibility_status=$2,visibility_status_revision=$3,
                registration_approval_decision_id=$4
             WHERE id=$1 AND visibility_status='pending_moderation'
               AND visibility_status_revision=$5",
        )
        .bind(book_id)
        .bind(after)
        .bind(next)
        .bind(if action == "approve" {
            Some(decision_id)
        } else {
            None
        })
        .bind(current_revision)
        .execute(&mut *tx)
        .await
        .map_err(|_| ModerationBooksError::Unavailable)?;
        sqlx::query(
            "INSERT INTO moderation_book_visibility_events
             (actor_user_id,book_id,before_status,after_status,before_revision,after_revision)
             VALUES($1,$2,'pending_moderation',$3,$4,$5)",
        )
        .bind(reviewer)
        .bind(book_id)
        .bind(after)
        .bind(current_revision)
        .bind(next)
        .execute(&mut *tx)
        .await
        .map_err(|_| ModerationBooksError::Unavailable)?;
        tx.commit()
            .await
            .map_err(|_| ModerationBooksError::Unavailable)?;
        Ok(())
    }

    /// A moderator can see exactly who *initially approved* this Book.
    /// Later holds, cover reviews or deletion decisions cannot overwrite it.
    pub async fn private_book_registration_approver(
        &self,
        session: &[u8; 32],
        book_id: i64,
    ) -> Result<Option<PrivateRegistrationApproval>, ModerationBooksError> {
        if book_id <= 0 {
            return Err(ModerationBooksError::Invalid);
        }
        let mut tx = self
            .pool()
            .begin()
            .await
            .map_err(|_| ModerationBooksError::Unavailable)?;
        current_moderator(&mut tx, session).await?;
        let row = sqlx::query(
            "SELECT d.reviewer_user_id,u.display_name,
                    EXTRACT(EPOCH FROM d.decided_at)::bigint AS approved_unix
             FROM books b
             JOIN book_registration_decisions d ON d.id=b.registration_approval_decision_id
               AND d.book_id=b.id AND d.outcome='approved'
             JOIN users u ON u.id=d.reviewer_user_id
             WHERE b.id=$1",
        )
        .bind(book_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| ModerationBooksError::Unavailable)?;
        tx.commit()
            .await
            .map_err(|_| ModerationBooksError::Unavailable)?;
        row.map(|r| {
            Ok(PrivateRegistrationApproval {
                reviewer_user_id: r
                    .try_get("reviewer_user_id")
                    .map_err(|_| ModerationBooksError::Unavailable)?,
                reviewer_name: r
                    .try_get("display_name")
                    .map_err(|_| ModerationBooksError::Unavailable)?,
                approved_unix: r
                    .try_get("approved_unix")
                    .map_err(|_| ModerationBooksError::Unavailable)?,
            })
        })
        .transpose()
    }
}

#[cfg(test)]
mod tests {
    use super::can_review_registration;

    #[test]
    fn only_administrators_may_review_their_own_registration() {
        assert!(!can_review_registration(Some(7), 7, false));
        assert!(can_review_registration(Some(7), 7, true));
        assert!(can_review_registration(Some(8), 7, false));
        assert!(can_review_registration(None, 7, false));
    }
}
