//! TEAM-09: current personal Team memberships and owner-only metadata.
use super::{db_error, validate_team, PgTranslationTeams, TeamError};
use sha2::{Digest, Sha256};

pub const WORKSPACE_TEAM_PAGE_SIZE: usize = 49;

#[derive(Clone, Debug, Eq, PartialEq, sqlx::FromRow)]
pub struct WorkspaceTeam {
    pub id: i64,
    pub name: String,
    pub slug: String,
    pub is_owner: bool,
    pub joined_on: String,
}

impl super::TranslationTeam {
    pub fn metadata_revision(&self) -> String {
        metadata_revision(&self.name, &self.description)
    }
}

fn metadata_revision(name: &str, description: &str) -> String {
    let mut hash = Sha256::new();
    hash.update(name.as_bytes());
    hash.update([0]);
    hash.update(description.as_bytes());
    format!("{:x}", hash.finalize())
}

impl PgTranslationTeams {
    /// Navigation discovery only: current Team workspace, actionable offers or
    /// the actor's own application history. No Team names or Book grants.
    pub async fn has_account_team_workspace(&self, actor: i64) -> Result<bool, TeamError> {
        if actor <= 0 {
            return Err(TeamError::Invalid);
        }
        sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM users actor
               WHERE actor.id=$1 AND actor.account_state='active' AND (
                 EXISTS(SELECT 1 FROM translation_teams t
                   JOIN translation_team_slugs s ON s.team_id=t.id AND s.is_current
                   WHERE t.owner_user_id=$1)
                 OR EXISTS(SELECT 1 FROM translation_team_members m
                   JOIN translation_teams t ON t.id=m.team_id
                   JOIN translation_team_slugs s ON s.team_id=t.id AND s.is_current
                   JOIN users owner ON owner.id=t.owner_user_id AND owner.account_state='active'
                   WHERE m.user_id=$1)
                 OR EXISTS(SELECT 1 FROM translation_team_invites i
                   JOIN translation_teams t ON t.id=i.team_id
                   JOIN users owner ON owner.id=t.owner_user_id AND owner.account_state='active'
                   WHERE i.invitee_user_id=$1 AND i.inviter_user_id=t.owner_user_id
                     AND i.status='pending' AND i.expires_at>now()
                     AND NOT EXISTS(SELECT 1 FROM translation_team_members m
                         WHERE m.team_id=i.team_id AND m.user_id=$1))
                 OR EXISTS(SELECT 1 FROM translation_team_applications a
                   WHERE a.applicant_user_id=$1)
               ))",
        )
        .bind(actor)
        .fetch_one(&self.pool)
        .await
        .map_err(db_error)
    }

    pub async fn workspace(
        &self,
        actor: i64,
        digest: &[u8; 32],
        before: Option<i64>,
    ) -> Result<Vec<WorkspaceTeam>, TeamError> {
        if actor <= 0 || before.is_some_and(|id| id <= 0) {
            return Err(TeamError::Invalid);
        }
        let rows = sqlx::query_as::<_, WorkspaceTeam>(
            "SELECT t.id,t.name,s.slug,t.owner_user_id=$1 AS is_owner,
                    to_char((CASE WHEN t.owner_user_id=$1 THEN t.created_at
                                  ELSE m.joined_at END) AT TIME ZONE 'Europe/Moscow',
                            'DD.MM.YYYY') AS joined_on
             FROM translation_teams t
             JOIN users owner ON owner.id=t.owner_user_id AND owner.account_state='active'
             JOIN users actor ON actor.id=$1 AND actor.account_state='active'
             JOIN sessions live ON live.user_id=actor.id AND live.token_hash=$2::bytea
                  AND live.revoked_at IS NULL AND live.expires_at>now()
             JOIN translation_team_slugs s ON s.team_id=t.id AND s.is_current
             LEFT JOIN translation_team_members m ON m.team_id=t.id AND m.user_id=$1
             WHERE (t.owner_user_id=$1 OR m.user_id=$1)
               AND ($3::bigint IS NULL OR t.id<$3)
             ORDER BY t.id DESC LIMIT $4",
        )
        .bind(actor)
        .bind(digest.as_slice())
        .bind(before)
        .bind((WORKSPACE_TEAM_PAGE_SIZE + 1) as i64)
        .fetch_all(&self.pool)
        .await
        .map_err(db_error)?;
        Ok(rows)
    }

    /// Edit cosmetic fields only, using an expected revision under the Team lock.
    pub async fn update_metadata(
        &self,
        actor: i64,
        digest: &[u8; 32],
        team: i64,
        expected: &str,
        name: &str,
        description: &str,
    ) -> Result<(), TeamError> {
        if actor <= 0 || team <= 0 || expected.len() != 64 {
            return Err(TeamError::Invalid);
        }
        let (name, description) = validate_team(name, description)?;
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
        let current: (String, String) = sqlx::query_as(
            "SELECT name,description FROM translation_teams
             WHERE id=$1 AND owner_user_id=$2 FOR UPDATE",
        )
        .bind(team)
        .bind(actor)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_error)?
        .ok_or(TeamError::Missing)?;
        if metadata_revision(&current.0, &current.1) != expected {
            return Err(TeamError::Conflict);
        }
        sqlx::query(
            "UPDATE translation_teams SET name=$3,description=$4
             WHERE id=$1 AND owner_user_id=$2",
        )
        .bind(team)
        .bind(actor)
        .bind(name)
        .bind(description)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        tx.commit().await.map_err(db_error)
    }
}
