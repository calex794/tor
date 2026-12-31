//! TEAM-06: private roster and self-withdrawal. Team membership never owns a Book.
use super::{
    assignment::{lock_teams, require_live},
    db_error, PgTeamBooks, TeamError,
};
use sqlx::{Postgres, Transaction};

#[derive(Clone, Debug, Eq, PartialEq, sqlx::FromRow)]
pub struct ManagedTeamMember {
    pub user_id: i64,
    pub display_name: String,
    pub is_owner: bool,
    pub is_public: bool,
    pub is_active: bool,
}

impl PgTeamBooks {
    /// Owner-only roster, including hidden and inactive accounts and the owner.
    /// No email, credentials or private Book information are projected.
    pub async fn managed_roster(
        &self,
        actor: i64,
        digest: &[u8; 32],
        team: i64,
        after: i64,
        limit: i64,
    ) -> Result<Vec<ManagedTeamMember>, TeamError> {
        if actor <= 0 || team <= 0 || after < 0 || !(1..=100).contains(&limit) {
            return Err(TeamError::Invalid);
        }
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        sqlx::query("SET LOCAL statement_timeout = '2s'")
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        sqlx::query("SET LOCAL lock_timeout = '500ms'")
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        require_live(&mut tx, actor, digest).await?;
        // Serialize with visibility changes, member removal and admissions.
        let owner: Option<i64> = sqlx::query_scalar(
            "SELECT id FROM translation_teams
             WHERE id=$2 AND owner_user_id=$1 FOR SHARE",
        )
        .bind(actor)
        .bind(team)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_error)?;
        owner.ok_or(TeamError::Missing)?;
        let rows = sqlx::query_as::<_, ManagedTeamMember>(
            "SELECT roster.user_id,u.display_name,roster.is_owner,roster.is_public,
                    (u.account_state='active') AS is_active
             FROM (
                 SELECT owner_user_id AS user_id,TRUE AS is_owner,
                        owner_is_public AS is_public
                 FROM translation_teams WHERE id=$1
                 UNION ALL
                 SELECT user_id,FALSE,is_public FROM translation_team_members
                 WHERE team_id=$1
             ) roster JOIN users u ON u.id=roster.user_id
             WHERE roster.user_id>$2
             ORDER BY roster.user_id LIMIT $3",
        )
        .bind(team)
        .bind(after)
        .bind(limit)
        .fetch_all(&mut *tx)
        .await
        .map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(rows)
    }

    /// The actor can withdraw only their own membership. The owner has no
    /// leave operation; team ownership transfer is deliberately not supported.
    pub async fn leave_team(
        &self,
        actor: i64,
        digest: &[u8; 32],
        team: i64,
    ) -> Result<(), TeamError> {
        if actor <= 0 || team <= 0 {
            return Err(TeamError::Invalid);
        }
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        require_live(&mut tx, actor, digest).await?;
        lock_teams(&mut tx, &[team]).await?;
        let owner: i64 =
            sqlx::query_scalar("SELECT owner_user_id FROM translation_teams WHERE id=$1")
                .bind(team)
                .fetch_one(&mut *tx)
                .await
                .map_err(db_error)?;
        if owner == actor {
            return Err(TeamError::Missing);
        }
        unlink_member(&mut tx, team, actor).await?;
        tx.commit().await.map_err(db_error)
    }
}

/// Caller holds the Team lock. Both exclusion by the owner and self-leave
/// use this transaction; a Book transfer takes the same Team lock before
/// the Book lock, so the unlink always uses the current canonical owner.
pub(super) async fn unlink_member(
    tx: &mut Transaction<'_, Postgres>,
    team_id: i64,
    member_id: i64,
) -> Result<(), TeamError> {
    let removed: Option<i64> = sqlx::query_scalar(
        "DELETE FROM translation_team_members
         WHERE team_id=$1 AND user_id=$2 RETURNING user_id",
    )
    .bind(team_id)
    .bind(member_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db_error)?;
    removed.ok_or(TeamError::Missing)?;
    sqlx::query(
        "UPDATE translation_team_books tb SET is_active=FALSE,updated_at=now()
         FROM books b WHERE tb.team_id=$1 AND b.id=tb.book_id
           AND b.owner_user_id=$2 AND tb.is_active",
    )
    .bind(team_id)
    .bind(member_id)
    .execute(&mut **tx)
    .await
    .map_err(db_error)?;

    Ok(())
}
