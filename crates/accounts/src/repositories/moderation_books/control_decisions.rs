//! The existing live-role, compare-and-set decisions and their immutable audit.
use super::{current_site_reviewer, ModerationBooksError};
use crate::repositories::PgAccounts;

fn checked_reason(
    reason: Option<&str>,
    required: bool,
) -> Result<Option<&str>, ModerationBooksError> {
    let reason = reason.map(str::trim).filter(|value| !value.is_empty());
    if (required && reason.is_none())
        || reason.is_some_and(|value| value.contains('\0') || value.chars().count() > 2000)
    {
        return Err(ModerationBooksError::Invalid);
    }
    Ok(reason)
}

impl PgAccounts {
    /// Lock live role/session and book in the same transaction as its audit.
    /// This can only change the moderation hold; an author decides whether
    /// the book is a draft or public through the existing publisher.
    pub async fn moderate_book_hold(
        &self,
        session: &[u8; 32],
        book_id: i64,
        expected_hold: bool,
        new_hold: bool,
    ) -> Result<(), ModerationBooksError> {
        self.moderate_book_hold_with_reason(session, book_id, expected_hold, new_hold, None)
            .await
    }

    pub async fn moderate_book_hold_with_reason(
        &self,
        session: &[u8; 32],
        book_id: i64,
        expected_hold: bool,
        new_hold: bool,
        reason: Option<&str>,
    ) -> Result<(), ModerationBooksError> {
        if book_id <= 0 || expected_hold == new_hold {
            return Err(ModerationBooksError::Invalid);
        }
        let mut tx = self
            .pool()
            .begin()
            .await
            .map_err(|_| ModerationBooksError::Unavailable)?;
        let (actor, administrator) = current_site_reviewer(&mut tx, session).await?;
        let reason = checked_reason(reason, administrator && new_hold)?;
        let previous: Option<bool> = sqlx::query_scalar(
            "SELECT admin_hold FROM books WHERE id=$1 AND NOT is_deleted
             FOR UPDATE",
        )
        .bind(book_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| ModerationBooksError::Unavailable)?;
        let Some(previous) = previous else {
            return Err(ModerationBooksError::Missing);
        };
        if previous != expected_hold {
            return Err(ModerationBooksError::Stale);
        }
        sqlx::query("UPDATE books SET admin_hold=$2 WHERE id=$1")
            .bind(book_id)
            .bind(new_hold)
            .execute(&mut *tx)
            .await
            .map_err(|_| ModerationBooksError::Unavailable)?;
        sqlx::query(
            "INSERT INTO moderation_book_hold_events
             (actor_user_id,book_id,before_hold,after_hold,reason)
             VALUES($1,$2,$3,$4,$5)",
        )
        .bind(actor)
        .bind(book_id)
        .bind(previous)
        .bind(new_hold)
        .bind(reason)
        .execute(&mut *tx)
        .await
        .map_err(|_| ModerationBooksError::Unavailable)?;
        tx.commit()
            .await
            .map_err(|_| ModerationBooksError::Unavailable)?;
        Ok(())
    }
    /// S020: only a live site moderator/administrator may modify the
    /// NEwBOO four-state moderation visibility. Never change publication,
    /// chapter visibility, access level, rights or the independent hold.
    pub async fn moderate_book_visibility(
        &self,
        session: &[u8; 32],
        book_id: i64,
        expected_revision: i64,
        expected_status: &str,
        requested_status: &str,
    ) -> Result<i64, ModerationBooksError> {
        self.moderate_book_visibility_with_reason(
            session,
            book_id,
            expected_revision,
            expected_status,
            requested_status,
            None,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn moderate_book_visibility_with_reason(
        &self,
        session: &[u8; 32],
        book_id: i64,
        expected_revision: i64,
        expected_status: &str,
        requested_status: &str,
        reason: Option<&str>,
    ) -> Result<i64, ModerationBooksError> {
        const STATES: [&str; 4] = ["active", "hidden", "pending_moderation", "blocked"];
        if book_id <= 0
            || expected_revision <= 0
            || !STATES.contains(&expected_status)
            || !STATES.contains(&requested_status)
            || expected_status == requested_status
        {
            return Err(ModerationBooksError::Invalid);
        }
        let mut tx = self
            .pool()
            .begin()
            .await
            .map_err(|_| ModerationBooksError::Unavailable)?;
        // Live session + role FOR SHARE; concurrent role revocation waits.
        let (actor, administrator) = current_site_reviewer(&mut tx, session).await?;
        let reason = checked_reason(reason, administrator && requested_status != "active")?;
        let row: Option<(String, i64)> = sqlx::query_as(
            "SELECT visibility_status,visibility_status_revision
             FROM books WHERE id=$1 AND NOT is_deleted FOR UPDATE",
        )
        .bind(book_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| ModerationBooksError::Unavailable)?;
        let (previous, revision) = row.ok_or(ModerationBooksError::Missing)?;
        if revision != expected_revision || previous != expected_status {
            return Err(ModerationBooksError::Stale);
        }
        // First registration approval cannot be substituted by visibility edit.
        if previous == "pending_moderation" || requested_status == "active" {
            let required: (bool, Option<i64>) = sqlx::query_as(
                "SELECT registration_requires_review,registration_approval_decision_id
                 FROM books WHERE id=$1",
            )
            .bind(book_id)
            .fetch_one(&mut *tx)
            .await
            .map_err(|_| ModerationBooksError::Unavailable)?;
            if (previous == "pending_moderation" && required.0)
                || (requested_status == "active" && required.0 && required.1.is_none())
            {
                return Err(ModerationBooksError::Stale);
            }
        }
        let next = revision.checked_add(1).ok_or(ModerationBooksError::Stale)?;
        sqlx::query(
            "UPDATE books SET visibility_status=$2,visibility_status_revision=$3
             WHERE id=$1 AND visibility_status_revision=$4",
        )
        .bind(book_id)
        .bind(requested_status)
        .bind(next)
        .bind(revision)
        .execute(&mut *tx)
        .await
        .map_err(|_| ModerationBooksError::Unavailable)?;
        sqlx::query(
            "INSERT INTO moderation_book_visibility_events
             (actor_user_id,book_id,before_status,after_status,before_revision,after_revision,reason)
             VALUES($1,$2,$3,$4,$5,$6,$7)",
        )
        .bind(actor)
        .bind(book_id)
        .bind(previous)
        .bind(requested_status)
        .bind(revision)
        .bind(next)
        .bind(reason)
        .execute(&mut *tx)
        .await
        .map_err(|_| ModerationBooksError::Unavailable)?;
        tx.commit()
            .await
            .map_err(|_| ModerationBooksError::Unavailable)?;
        Ok(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restriction_requires_nonempty_bounded_reason_for_administrator() {
        assert!(checked_reason(None, true).is_err());
        assert!(checked_reason(Some(" \n "), true).is_err());
        assert!(checked_reason(Some("x\0y"), true).is_err());
        assert!(checked_reason(Some(&"я".repeat(2001)), true).is_err());
        assert_eq!(
            checked_reason(Some("  Проверено  "), true).unwrap(),
            Some("Проверено")
        );
        assert_eq!(checked_reason(None, false).unwrap(), None);
    }
}
