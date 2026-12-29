//! Account-owned permission for new catalog books; independent of roles and ownership.
use super::PgAccounts;

#[derive(Debug, PartialEq, Eq)]
pub enum BookCreationPermissionError {
    Denied,
    Missing,
    Conflict,
    Unavailable,
}

impl From<sqlx::Error> for BookCreationPermissionError {
    fn from(_: sqlx::Error) -> Self {
        Self::Unavailable
    }
}

#[derive(sqlx::FromRow)]
pub struct BookCreationAccount {
    pub id: i64,
    pub display_name: String,
    pub account_state: String,
    pub can_create_books: bool,
    pub administrator: bool,
}

impl PgAccounts {
    /// Presentation and early request rejection only. Creation rechecks under a row lock.
    pub async fn book_creation_allowed(&self, user_id: i64) -> Result<bool, sqlx::Error> {
        sqlx::query_scalar(
            "SELECT u.can_create_books OR EXISTS(
                 SELECT 1 FROM account_roles r WHERE r.user_id=u.id
                 AND r.role='administrator' AND r.is_active)
             FROM users u WHERE u.id=$1 AND u.account_state='active'",
        )
        .bind(user_id)
        .fetch_optional(self.pool())
        .await
        .map(|value| value.unwrap_or(false))
    }

    /// Exact ID or case-insensitive exact display name. No email or credential projection.
    pub async fn search_book_creation_accounts(
        &self,
        digest: &[u8; 32],
        search: &str,
    ) -> Result<Vec<BookCreationAccount>, sqlx::Error> {
        let id = search.parse::<i64>().ok().filter(|id| *id > 0);
        sqlx::query_as(
            "SELECT u.id,u.display_name,u.account_state,u.can_create_books,
                 EXISTS(SELECT 1 FROM account_roles r WHERE r.user_id=u.id
                     AND r.role='administrator' AND r.is_active) AS administrator
             FROM users u
             WHERE (u.id=$2 OR lower(u.display_name)=lower($3))
               AND EXISTS(SELECT 1 FROM sessions s JOIN users a ON a.id=s.user_id
                 JOIN account_roles r ON r.user_id=a.id
                 WHERE s.token_hash=$1 AND s.revoked_at IS NULL
                   AND s.expires_at>clock_timestamp() AND a.account_state='active'
                   AND r.role='administrator' AND r.is_active)
             ORDER BY u.id LIMIT 40",
        )
        .bind(digest.as_slice())
        .bind(id)
        .bind(search)
        .fetch_all(self.pool())
        .await
    }

    /// A live administrator may grant/revoke. Serialize with role changes and
    /// take the same target row lock that the book transaction holds in SHARE mode.
    pub async fn set_book_creation_permission(
        &self,
        digest: &[u8; 32],
        target: i64,
        expected: bool,
        enabled: bool,
    ) -> Result<(), BookCreationPermissionError> {
        use BookCreationPermissionError::{Conflict, Denied, Missing};
        let mut tx = self.pool().begin().await?;
        sqlx::query("SELECT pg_advisory_xact_lock(18001,1)")
            .execute(&mut *tx)
            .await?;
        let actor: i64 = sqlx::query_scalar("SELECT user_id FROM sessions WHERE token_hash=$1")
            .bind(digest.as_slice())
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(Denied)?;
        let account: Option<i64> = sqlx::query_scalar(
            "SELECT id FROM users WHERE id=$1 AND account_state='active' FOR SHARE",
        )
        .bind(actor)
        .fetch_optional(&mut *tx)
        .await?;
        let live: Option<i64> = sqlx::query_scalar(
            "SELECT user_id FROM sessions WHERE token_hash=$1 AND user_id=$2
             AND revoked_at IS NULL AND expires_at>clock_timestamp() FOR SHARE",
        )
        .bind(digest.as_slice())
        .bind(actor)
        .fetch_optional(&mut *tx)
        .await?;
        let admin: Option<i64> = sqlx::query_scalar(
            "SELECT user_id FROM account_roles
             WHERE user_id=$1 AND role='administrator' AND is_active FOR SHARE",
        )
        .bind(actor)
        .fetch_optional(&mut *tx)
        .await?;
        if account != Some(actor) || live != Some(actor) || admin != Some(actor) {
            return Err(Denied);
        }
        let current: bool =
            sqlx::query_scalar("SELECT can_create_books FROM users WHERE id=$1 FOR UPDATE")
                .bind(target)
                .fetch_optional(&mut *tx)
                .await?
                .ok_or(Missing)?;
        // Administrators have implicit permission; do not alter their separate flag.
        let target_admin: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM account_roles WHERE user_id=$1
             AND role='administrator' AND is_active)",
        )
        .bind(target)
        .fetch_one(&mut *tx)
        .await?;
        if target_admin {
            return Err(Conflict);
        }
        if current == enabled {
            tx.commit().await?;
            return Ok(());
        }
        if current != expected {
            return Err(Conflict);
        }
        sqlx::query("UPDATE users SET can_create_books=$2 WHERE id=$1")
            .bind(target)
            .bind(enabled)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "INSERT INTO account_book_creation_events(user_id,changed_by,enabled)
             VALUES($1,$2,$3)",
        )
        .bind(target)
        .bind(actor)
        .bind(enabled)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }
}
