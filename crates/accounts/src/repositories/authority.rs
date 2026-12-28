use super::PgAccounts;
use std::time::Duration;
use tor_contracts::auth::{AccountRole, Actor, SessionActor, UserId};

#[derive(Debug)]
pub enum AuthorityError {
    Denied,
    LastAdministrator,
    Unavailable,
}
impl From<sqlx::Error> for AuthorityError {
    fn from(_: sqlx::Error) -> Self {
        Self::Unavailable
    }
}

impl PgAccounts {
    /// Identity-only port for readers and other callers that do not grant
    /// roles. Keep the same live-account predicates and deadlines as the
    /// full authority lookup, without querying three irrelevant role rows.
    pub async fn active_session_user(&self, digest: &[u8; 32]) -> Result<Option<i64>, sqlx::Error> {
        tokio::time::timeout(
            Duration::from_millis(300),
            self.read_active_session_user(digest),
        )
        .await
        .map_err(|_| sqlx::Error::PoolTimedOut)?
        .inspect(|id| crate::services::admission::verified(*digest, *id))
    }

    async fn read_active_session_user(
        &self,
        digest: &[u8; 32],
    ) -> Result<Option<i64>, sqlx::Error> {
        let mut tx = self
            .pool()
            .begin_with(
                "BEGIN READ ONLY;
                 SET LOCAL statement_timeout='200ms';
                 SET LOCAL lock_timeout='25ms'",
            )
            .await?;
        let id: Option<i64> = sqlx::query_scalar(
            "SELECT u.id FROM sessions s JOIN users u ON u.id=s.user_id
             WHERE s.token_hash=$1 AND s.revoked_at IS NULL
               AND s.expires_at>now() AND u.account_state='active'",
        )
        .bind(digest.as_slice())
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(id.filter(|id| UserId::new(*id).is_ok()))
    }

    /// Header-only identity projection: the same bounded live-session lookup,
    /// without a second profile query or an email address in the response.
    pub async fn active_session_header(
        &self,
        digest: &[u8; 32],
    ) -> Result<Option<(i64, String)>, sqlx::Error> {
        self.active_session_header_with_admin(digest)
            .await
            .map(|row| row.map(|(id, name, _)| (id, name)))
    }

    /// The role is a presentation hint only. The destination independently
    /// checks its live authority; no extra query or session state is needed.
    pub async fn active_session_header_with_admin(
        &self,
        digest: &[u8; 32],
    ) -> Result<Option<(i64, String, bool)>, sqlx::Error> {
        self.active_session_header_with_permissions(digest)
            .await
            .map(|row| row.map(|(id, name, admin, _)| (id, name, admin)))
    }

    /// Keep the creation permission in the same live header query, not in a cookie.
    pub async fn active_session_header_with_permissions(
        &self,
        digest: &[u8; 32],
    ) -> Result<Option<(i64, String, bool, bool)>, sqlx::Error> {
        tokio::time::timeout(
            Duration::from_millis(300),
            self.read_active_session_header(digest),
        )
        .await
        .map_err(|_| sqlx::Error::PoolTimedOut)?
        .inspect(|id| crate::services::admission::verified(*digest, id.as_ref().map(|row| row.0)))
    }

    async fn read_active_session_header(
        &self,
        digest: &[u8; 32],
    ) -> Result<Option<(i64, String, bool, bool)>, sqlx::Error> {
        let mut tx = self
            .pool()
            .begin_with(
                "BEGIN READ ONLY;
                 SET LOCAL statement_timeout='200ms';
                 SET LOCAL lock_timeout='25ms'",
            )
            .await?;
        let row: Option<(i64, String, bool, bool)> = sqlx::query_as(
            "SELECT u.id, CASE WHEN strpos(lower(u.display_name),u.email_normalized)=0
                                      AND btrim(u.display_name) <> ''
                               THEN u.display_name ELSE 'Кабинет' END,
               EXISTS(SELECT 1 FROM account_roles r WHERE r.user_id=u.id AND r.role='administrator' AND r.is_active),
               u.can_create_books
             FROM sessions s JOIN users u ON u.id=s.user_id
             WHERE s.token_hash=$1 AND s.revoked_at IS NULL
               AND s.expires_at>now() AND u.account_state='active'",
        )
        .bind(digest.as_slice())
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(row.filter(|(id, _, _, _)| UserId::new(*id).is_ok()))
    }

    pub async fn session_actor(
        &self,
        digest: &[u8; 32],
    ) -> Result<Option<SessionActor>, sqlx::Error> {
        // Dropping a caller's future alone does not stop an in-flight SQL query.
        // Bound the server work as well as pool acquisition so an authority lock
        // cannot retain every connection shared with reader requests.
        tokio::time::timeout(Duration::from_millis(300), self.read_session_actor(digest))
            .await
            .map_err(|_| sqlx::Error::PoolTimedOut)?
            .inspect(|id| {
                let user = id.as_ref().map(|row| row.actor.user_id.get());
                crate::services::admission::verified(*digest, user);
            })
    }

    async fn read_session_actor(
        &self,
        digest: &[u8; 32],
    ) -> Result<Option<SessionActor>, sqlx::Error> {
        // Preserve the existing read-only and server-side deadlines, but
        // establish them in the transaction's initial round trip.
        let mut tx = self
            .pool()
            .begin_with(
                "BEGIN READ ONLY;
                 SET LOCAL statement_timeout='200ms';
                 SET LOCAL lock_timeout='25ms'",
            )
            .await?;
        let row: Option<(i64,bool,bool,bool)> = sqlx::query_as(
            "SELECT u.id,
               EXISTS(SELECT 1 FROM account_roles r WHERE r.user_id=u.id AND r.role='author' AND r.is_active),
               EXISTS(SELECT 1 FROM account_roles r WHERE r.user_id=u.id AND r.role='moderator' AND r.is_active),
               EXISTS(SELECT 1 FROM account_roles r WHERE r.user_id=u.id AND r.role='administrator' AND r.is_active)
             FROM users u JOIN sessions s ON s.user_id=u.id
             WHERE s.token_hash=$1 AND s.revoked_at IS NULL AND s.expires_at>now() AND u.account_state='active'",
        ).bind(digest.as_slice()).fetch_optional(&mut *tx).await?;
        tx.commit().await?;
        Ok(row.and_then(|(id, author, moderator, administrator)| {
            UserId::new(id).ok().map(|user_id| SessionActor {
                actor: Actor { user_id },
                author,
                moderator,
                administrator,
            })
        }))
    }

    /// H/I consume this port with the current session proof, not a claimed admin ID.
    /// Role revocation serializes with grants and is visible on the next call.
    pub async fn change_account_role(
        &self,
        session: &[u8; 32],
        target: UserId,
        role: AccountRole,
        enabled: bool,
    ) -> Result<(), AuthorityError> {
        let mut tx = self.pool().begin().await?;
        sqlx::query("SELECT pg_advisory_xact_lock(18001,1)")
            .execute(&mut *tx)
            .await?;
        let actor: Option<i64> =
            sqlx::query_scalar("SELECT user_id FROM sessions WHERE token_hash=$1")
                .bind(session.as_slice())
                .fetch_optional(&mut *tx)
                .await?;
        let actor = actor.ok_or(AuthorityError::Denied)?;
        let active: Option<i64> = sqlx::query_scalar(
            "SELECT id FROM users WHERE id=$1 AND account_state='active' FOR SHARE",
        )
        .bind(actor)
        .fetch_optional(&mut *tx)
        .await?;
        if active.is_none() {
            return Err(AuthorityError::Denied);
        }
        let live: Option<i64> = sqlx::query_scalar("SELECT user_id FROM sessions WHERE token_hash=$1 AND revoked_at IS NULL AND expires_at>now() FOR SHARE")
            .bind(session.as_slice()).fetch_optional(&mut *tx).await?;
        // Lock the actor's active admin grant as well as the session.
        // Revoking the role must not race with a new privileged grant.
        let admin: Option<i64> = sqlx::query_scalar(
            "SELECT user_id FROM account_roles
             WHERE user_id=$1 AND role='administrator' AND is_active
             FOR SHARE",
        )
        .bind(actor)
        .fetch_optional(&mut *tx)
        .await?;
        if live != Some(actor) || admin != Some(actor) {
            return Err(AuthorityError::Denied);
        }
        // Never pre-grant privileges to suspended or closed accounts.
        // FOR SHARE serializes this check with a concurrent state change.
        // Revocations remain permitted even when a target is inactive.
        if enabled {
            let target_active: Option<i64> = sqlx::query_scalar(
                "SELECT id FROM users WHERE id=$1 AND account_state='active' FOR SHARE",
            )
            .bind(target.get())
            .fetch_optional(&mut *tx)
            .await?;
            if target_active.is_none() {
                return Err(AuthorityError::Denied);
            }
        }
        if role == AccountRole::Administrator && !enabled {
            let others: i64=sqlx::query_scalar("SELECT count(*) FROM account_roles r JOIN users u ON u.id=r.user_id WHERE r.role='administrator' AND r.is_active AND u.account_state='active' AND r.user_id<>$1")
                .bind(target.get()).fetch_one(&mut *tx).await?;
            if others == 0 {
                return Err(AuthorityError::LastAdministrator);
            }
        }
        sqlx::query("INSERT INTO account_roles(user_id,role,is_active) VALUES($1,$2,$3) ON CONFLICT(user_id,role) DO UPDATE SET is_active=EXCLUDED.is_active")
            .bind(target.get()).bind(role.as_str()).bind(enabled).execute(&mut *tx).await?;
        sqlx::query(
            "INSERT INTO account_role_events(user_id,role,value,changed_by) VALUES($1,$2,$3,$4)",
        )
        .bind(target.get())
        .bind(role.as_str())
        .bind(if enabled { "granted" } else { "revoked" })
        .bind(actor)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }
}
