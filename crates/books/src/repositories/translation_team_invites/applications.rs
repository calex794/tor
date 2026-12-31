//! TEAM-07A / S027: owner-reviewed applications and invitation reconciliation.
use super::{db_error, PgTeamInvites, TeamError};
use sqlx::{Postgres, Transaction};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TeamApplication {
    pub id: i64,
    pub team_id: i64,
    pub team_name: String,
    pub applicant_user_id: i64,
    pub applicant_name: String,
    pub status: String,
}

#[derive(Clone, Debug, Eq, PartialEq, sqlx::FromRow)]
pub struct TeamRecruitment {
    pub enabled: bool,
    pub can_apply: bool,
    pub pending_id: Option<i64>,
}

type ApplicationRow = (i64, i64, String, i64, String, String);

fn decode(row: ApplicationRow) -> TeamApplication {
    let (id, team_id, team_name, applicant_user_id, applicant_name, status) = row;
    TeamApplication {
        id,
        team_id,
        team_name,
        applicant_user_id,
        applicant_name,
        status,
    }
}

async fn lock_team(
    tx: &mut Transaction<'_, Postgres>,
    team: i64,
) -> Result<(i64, bool, bool), TeamError> {
    sqlx::query_as(
        "SELECT t.owner_user_id,t.accepts_applications,t.public_profile_enabled
         FROM translation_teams t
         JOIN users u ON u.id=t.owner_user_id AND u.account_state='active'
         WHERE t.id=$1 FOR UPDATE OF t",
    )
    .bind(team)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db_error)?
    .ok_or(TeamError::Missing)
}

async fn is_member(
    tx: &mut Transaction<'_, Postgres>,
    team: i64,
    actor: i64,
) -> Result<bool, TeamError> {
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM translation_team_members
         WHERE team_id=$1 AND user_id=$2)",
    )
    .bind(team)
    .bind(actor)
    .fetch_one(&mut **tx)
    .await
    .map_err(db_error)
}

fn check_ids(ids: &[i64]) -> Result<(), TeamError> {
    if ids.iter().any(|id| *id <= 0) {
        return Err(TeamError::Invalid);
    }
    Ok(())
}

impl PgTeamInvites {
    pub(super) async fn application_transaction(
        &self,
        actor: i64,
        digest: &[u8; 32],
    ) -> Result<Transaction<'_, Postgres>, TeamError> {
        check_ids(&[actor])?;
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        let live: Option<i64> = sqlx::query_scalar(
            "SELECT u.id FROM users u JOIN sessions s ON s.user_id=u.id
             WHERE u.id=$1 AND u.account_state='active' AND s.token_hash=$2::bytea
               AND s.revoked_at IS NULL AND s.expires_at>now() FOR SHARE OF u,s",
        )
        .bind(actor)
        .bind(digest.as_slice())
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_error)?;
        if live.is_none() {
            return Err(TeamError::Missing);
        }
        Ok(tx)
    }

    /// Public recruitment is visible only for a published Team. An owner
    /// can inspect their own private Team; only the live applicant sees
    /// their exact pending request ID.
    pub async fn recruitment(
        &self,
        identity: Option<(i64, &[u8; 32])>,
        team: i64,
    ) -> Result<TeamRecruitment, TeamError> {
        check_ids(&[team])?;
        let mut tx = match identity {
            Some((actor, digest)) => self.application_transaction(actor, digest).await?,
            None => self.pool.begin().await.map_err(db_error)?,
        };
        sqlx::query("SET LOCAL statement_timeout = '500ms'")
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        let actor = identity.map(|(actor, _)| actor);
        let row = sqlx::query_as::<_, TeamRecruitment>(
            "SELECT t.accepts_applications AS enabled,
                    (t.public_profile_enabled AND t.accepts_applications
                       AND t.owner_user_id IS DISTINCT FROM $2
                       AND NOT EXISTS(SELECT 1 FROM translation_team_members m
                          WHERE m.team_id=t.id AND m.user_id=$2)) AS can_apply,
                    (SELECT a.id FROM translation_team_applications a
                     WHERE a.team_id=t.id AND a.applicant_user_id=$2
                       AND a.status='pending') AS pending_id
             FROM translation_teams t
             JOIN users owner ON owner.id=t.owner_user_id AND owner.account_state='active'
             WHERE t.id=$1 AND (t.public_profile_enabled OR t.owner_user_id=$2)",
        )
        .bind(team)
        .bind(actor)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_error)?
        .ok_or(TeamError::Missing)?;
        tx.commit().await.map_err(db_error)?;
        Ok(row)
    }

    /// The owner may close new submissions without cancelling existing requests.
    pub async fn set_applications_enabled(
        &self,
        actor: i64,
        digest: &[u8; 32],
        team: i64,
        enabled: bool,
    ) -> Result<(), TeamError> {
        check_ids(&[team])?;
        let mut tx = self.application_transaction(actor, digest).await?;
        let (owner, _, _) = lock_team(&mut tx, team).await?;
        if owner != actor {
            return Err(TeamError::Missing);
        }
        sqlx::query("UPDATE translation_teams SET accepts_applications=$2 WHERE id=$1")
            .bind(team)
            .bind(enabled)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        tx.commit().await.map_err(db_error)
    }

    /// Repeating an active application returns its existing ID. A new request
    /// after a final decision receives its own record. No membership here.
    pub async fn apply(&self, actor: i64, digest: &[u8; 32], team: i64) -> Result<i64, TeamError> {
        check_ids(&[team])?;
        let mut tx = self.application_transaction(actor, digest).await?;
        let (owner, enabled, published) = lock_team(&mut tx, team).await?;
        // Never allow probing a formerly private Team through a write command.
        if !enabled || !published {
            return Err(TeamError::Missing);
        }
        if owner == actor || is_member(&mut tx, team, actor).await? {
            return Err(TeamError::Conflict);
        }
        let id: i64 = sqlx::query_scalar(
            "INSERT INTO translation_team_applications(team_id,applicant_user_id)
             VALUES($1,$2) ON CONFLICT (team_id,applicant_user_id)
               WHERE status='pending' DO UPDATE SET status='pending'
             RETURNING id",
        )
        .bind(team)
        .bind(actor)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_error)?;
        super::notices::queue(
            &mut tx,
            "team.application.requested",
            team,
            actor,
            owner,
            &id.to_string(),
        )
        .await?;
        tx.commit().await.map_err(db_error)?;
        Ok(id)
    }

    /// An owner approves/declines a specific pending application. A withdrawn
    /// or superseded request cannot be approved by a stale form.
    pub async fn decide_application(
        &self,
        actor: i64,
        digest: &[u8; 32],
        team: i64,
        application: i64,
        accept: bool,
    ) -> Result<(), TeamError> {
        check_ids(&[team, application])?;
        let mut tx = self.application_transaction(actor, digest).await?;
        let (owner, _, _) = lock_team(&mut tx, team).await?;
        if owner != actor {
            return Err(TeamError::Missing);
        }
        let (applicant, status): (i64, String) = sqlx::query_as(
            "SELECT applicant_user_id,status FROM translation_team_applications
             WHERE id=$1 AND team_id=$2 FOR UPDATE",
        )
        .bind(application)
        .bind(team)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_error)?
        .ok_or(TeamError::Missing)?;
        let desired = if accept { "accepted" } else { "declined" };
        if status == desired {
            return tx.commit().await.map_err(db_error);
        }
        if status != "pending" {
            return Err(TeamError::Conflict);
        }
        if accept {
            let active: Option<i64> = sqlx::query_scalar(
                "SELECT id FROM users WHERE id=$1 AND account_state='active' FOR SHARE",
            )
            .bind(applicant)
            .fetch_optional(&mut *tx)
            .await
            .map_err(db_error)?;
            if active.is_none() || applicant == actor {
                return Err(TeamError::Missing);
            }
            if is_member(&mut tx, team, applicant).await? {
                return Err(TeamError::Conflict);
            }
            sqlx::query(
                "INSERT INTO translation_team_members(team_id,user_id,application_id)
                 VALUES($1,$2,$3)",
            )
            .bind(team)
            .bind(applicant)
            .bind(application)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
            // The first successful admission wins. Do not invent an invite
            // digest or count a pending invitation as a second membership.
            sqlx::query(
                "UPDATE translation_team_invites
                 SET status=CASE WHEN expires_at<=now() THEN 'expired' ELSE 'superseded' END,
                     decided_at=now()
                 WHERE team_id=$1 AND invitee_user_id=$2 AND status='pending'",
            )
            .bind(team)
            .bind(applicant)
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        }
        sqlx::query(
            "UPDATE translation_team_applications SET status=$2,decided_at=now()
             WHERE id=$1 AND status='pending'",
        )
        .bind(application)
        .bind(desired)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        super::notices::queue(
            &mut tx,
            if accept {
                "team.application.accepted"
            } else {
                "team.application.declined"
            },
            team,
            actor,
            applicant,
            &application.to_string(),
        )
        .await?;
        tx.commit().await.map_err(db_error)
    }

    /// Only the applicant can withdraw this exact request, never membership.
    pub async fn withdraw_application(
        &self,
        actor: i64,
        digest: &[u8; 32],
        team: i64,
        application: i64,
    ) -> Result<(), TeamError> {
        check_ids(&[team, application])?;
        let mut tx = self.application_transaction(actor, digest).await?;
        lock_team(&mut tx, team).await?;
        let status: String = sqlx::query_scalar(
            "SELECT status FROM translation_team_applications
             WHERE id=$1 AND team_id=$2 AND applicant_user_id=$3 FOR UPDATE",
        )
        .bind(application)
        .bind(team)
        .bind(actor)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_error)?
        .ok_or(TeamError::Missing)?;
        if status == "withdrawn" {
            return tx.commit().await.map_err(db_error);
        }
        if status != "pending" {
            return Err(TeamError::Conflict);
        }
        sqlx::query(
            "UPDATE translation_team_applications SET status='withdrawn',decided_at=now()
             WHERE id=$1",
        )
        .bind(application)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        tx.commit().await.map_err(db_error)
    }

    /// Bounded owner inbox. Pagination key is the last returned request ID.
    pub async fn incoming_applications(
        &self,
        actor: i64,
        digest: &[u8; 32],
        team: i64,
        before: Option<i64>,
    ) -> Result<Vec<TeamApplication>, TeamError> {
        check_ids(&[team, before.unwrap_or(1)])?;
        let mut tx = self.application_transaction(actor, digest).await?;
        let owned: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM translation_teams WHERE id=$1 AND owner_user_id=$2)",
        )
        .bind(team)
        .bind(actor)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_error)?;
        if !owned {
            return Err(TeamError::Missing);
        }
        let rows: Vec<ApplicationRow> = sqlx::query_as(
            "SELECT a.id,a.team_id,t.name,a.applicant_user_id,u.display_name,a.status
             FROM translation_team_applications a
             JOIN translation_teams t ON t.id=a.team_id
             JOIN users u ON u.id=a.applicant_user_id
             WHERE a.team_id=$1 AND t.owner_user_id=$2 AND a.status='pending'
               AND ($3::bigint IS NULL OR a.id<$3)
             ORDER BY a.id DESC LIMIT 50",
        )
        .bind(team)
        .bind(actor)
        .bind(before)
        .fetch_all(&mut *tx)
        .await
        .map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(rows.into_iter().map(decode).collect())
    }

    /// Applicant's own request history, including final decisions.
    pub async fn outgoing_applications(
        &self,
        actor: i64,
        digest: &[u8; 32],
        before: Option<i64>,
    ) -> Result<Vec<TeamApplication>, TeamError> {
        check_ids(&[before.unwrap_or(1)])?;
        let mut tx = self.application_transaction(actor, digest).await?;
        let rows: Vec<ApplicationRow> = sqlx::query_as(
            "SELECT a.id,a.team_id,t.name,a.applicant_user_id,u.display_name,a.status
             FROM translation_team_applications a
             JOIN translation_teams t ON t.id=a.team_id
             JOIN users u ON u.id=a.applicant_user_id
             WHERE a.applicant_user_id=$1 AND ($2::bigint IS NULL OR a.id<$2)
             ORDER BY a.id DESC LIMIT 50",
        )
        .bind(actor)
        .bind(before)
        .fetch_all(&mut *tx)
        .await
        .map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(rows.into_iter().map(decode).collect())
    }
}
