use super::PgAccounts;
use sqlx::Connection as _;
use std::{
    sync::{
        atomic::{AtomicU8, Ordering},
        OnceLock,
    },
    time::Duration,
};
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
    pub async fn session_actor(
        &self,
        digest: &[u8; 32],
    ) -> Result<Option<SessionActor>, sqlx::Error> {
        // Dropping a caller's future alone does not stop an in-flight SQL query.
        // Bound the server work as well as pool acquisition so an authority lock
        // cannot retain every connection shared with reader requests.
        let probe = session_diagnostic_enabled().then(AtomicU8::default);
        let outcome = tokio::time::timeout(
            Duration::from_millis(300),
            self.read_session_actor(digest, probe.as_ref()),
        )
        .await;
        if let Some(probe) = probe.as_ref() {
            let reason = match &outcome {
                Err(_) => Some("outer_deadline"),
                Ok(Err(sqlx::Error::PoolTimedOut)) => Some("pool_timeout"),
                Ok(Err(sqlx::Error::Database(err))) => match err.code().as_deref() {
                    Some("57014") => Some("statement_cancelled"),
                    Some("55P03") => Some("lock_unavailable"),
                    _ => Some("database"),
                },
                Ok(Err(_)) => Some("other"),
                Ok(Ok(_)) => None,
            };
            if let Some(reason) = reason {
                let phase = match probe.load(Ordering::Relaxed) {
                    1 => "pool_acquire",
                    4 => "begin_setup",
                    2 => "actor_query",
                    3 => "commit",
                    _ => "initial",
                };
                eprintln!("session actor unavailable phase={phase} reason={reason}");
            }
        }
        outcome.map_err(|_| sqlx::Error::PoolTimedOut)?
    }

    async fn read_session_actor(
        &self,
        digest: &[u8; 32],
        probe: Option<&AtomicU8>,
    ) -> Result<Option<SessionActor>, sqlx::Error> {
        // Preserve the existing read-only and server-side deadlines, but
        // establish them in the transaction's initial round trip.
        const BEGIN_SESSION: &str = "BEGIN READ ONLY; SET LOCAL statement_timeout='200ms'; \
                                    SET LOCAL lock_timeout='25ms'";
        let mut conn;
        let mut tx = if probe.is_some() {
            session_phase(probe, 1);
            conn = self.pool().acquire().await?;
            session_phase(probe, 4);
            conn.begin_with(BEGIN_SESSION).await?
        } else {
            self.pool().begin_with(BEGIN_SESSION).await?
        };
        session_phase(probe, 2);
        let row: Option<(i64,bool,bool,bool)> = sqlx::query_as(
            "SELECT u.id,
               EXISTS(SELECT 1 FROM account_roles r WHERE r.user_id=u.id AND r.role='author' AND r.is_active),
               EXISTS(SELECT 1 FROM account_roles r WHERE r.user_id=u.id AND r.role='moderator' AND r.is_active),
               EXISTS(SELECT 1 FROM account_roles r WHERE r.user_id=u.id AND r.role='administrator' AND r.is_active)
             FROM users u JOIN sessions s ON s.user_id=u.id
             WHERE s.token_hash=$1 AND s.revoked_at IS NULL AND s.expires_at>now() AND u.account_state='active'",
        ).bind(digest.as_slice()).fetch_optional(&mut *tx).await?;
        session_phase(probe, 3);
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

fn session_diagnostic_enabled() -> bool {
    static DIAGNOSTIC: OnceLock<bool> = OnceLock::new();
    *DIAGNOSTIC.get_or_init(|| {
        std::env::var("GITHUB_ACTIONS").as_deref() == Ok("true")
            && std::env::var("TOR_FLOW_SCALE_DIAGNOSTIC_LOG").as_deref() == Ok("1")
    })
}

fn session_phase(probe: Option<&AtomicU8>, phase: u8) {
    if let Some(probe) = probe {
        probe.store(phase, Ordering::Relaxed);
    }
}
