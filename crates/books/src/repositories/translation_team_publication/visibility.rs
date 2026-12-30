//! TEAM-03A: independent public roster and per-Book placement.
use super::{unavailable, PgTeamPublication, TeamError};

#[derive(Clone, Debug, Eq, PartialEq, sqlx::FromRow)]
pub struct PublicTeamMember {
    pub user_id: i64,
    pub display_name: String,
    pub is_owner: bool,
}

impl PgTeamPublication {
    /// Public roster and count use exactly the same active-account projection.
    /// Keyset paging is bounded; private membership never leaks through it.
    pub async fn public_members(
        &self,
        team: i64,
        after_user_id: i64,
        limit: i64,
    ) -> Result<Vec<PublicTeamMember>, TeamError> {
        if team <= 0 || after_user_id < 0 || !(1..=100).contains(&limit) {
            return Err(TeamError::Invalid);
        }
        let mut tx = self.bounded_transaction().await?;
        let rows = sqlx::query_as::<_, PublicTeamMember>(
            "SELECT user_id,display_name,is_owner FROM translation_team_public_members
             WHERE team_id=$1 AND user_id>$2 ORDER BY user_id LIMIT $3",
        )
        .bind(team)
        .bind(after_user_id)
        .bind(limit)
        .fetch_all(&mut *tx)
        .await
        .map_err(unavailable)?;
        tx.commit().await.map_err(unavailable)?;
        Ok(rows)
    }

    pub async fn public_member_count(&self, team: i64) -> Result<i64, TeamError> {
        if team <= 0 {
            return Err(TeamError::Invalid);
        }
        let mut tx = self.bounded_transaction().await?;
        let count = sqlx::query_scalar(
            "SELECT count(*) FROM translation_team_public_members WHERE team_id=$1",
        )
        .bind(team)
        .fetch_one(&mut *tx)
        .await
        .map_err(unavailable)?;
        tx.commit().await.map_err(unavailable)?;
        Ok(count)
    }

    /// The Team owner controls the roster only. None applies to every row,
    /// including the owner, not merely a page of the roster.
    pub async fn set_member_visibility(
        &self,
        actor: i64,
        digest: &[u8; 32],
        team: i64,
        member: Option<i64>,
        public: bool,
    ) -> Result<(), TeamError> {
        if team <= 0 || member.is_some_and(|id| id <= 0) {
            return Err(TeamError::Invalid);
        }
        let mut tx = self.live_transaction(actor, digest).await?;
        let owner: Option<i64> = sqlx::query_scalar(
            "SELECT owner_user_id FROM translation_teams
             WHERE id=$2 AND owner_user_id=$1 FOR UPDATE",
        )
        .bind(actor)
        .bind(team)
        .fetch_optional(&mut *tx)
        .await
        .map_err(unavailable)?;
        if owner.is_none() {
            return Err(TeamError::Missing);
        }
        if member.is_none() || member == Some(actor) {
            sqlx::query("UPDATE translation_teams SET owner_is_public=$2 WHERE id=$1")
                .bind(team)
                .bind(public)
                .execute(&mut *tx)
                .await
                .map_err(unavailable)?;
        }
        if member != Some(actor) {
            let changed = sqlx::query(
                "UPDATE translation_team_members SET is_public=$3
                 WHERE team_id=$1 AND ($2::bigint IS NULL OR user_id=$2)",
            )
            .bind(team)
            .bind(member)
            .bind(public)
            .execute(&mut *tx)
            .await
            .map_err(unavailable)?;
            if member.is_some() && changed.rows_affected() != 1 {
                return Err(TeamError::Missing);
            }
        }
        tx.commit().await.map_err(unavailable)
    }

    /// Current Book owner controls whether their Book is placed in this Team.
    /// This does not grant named attribution or alter public access to the Book.
    pub async fn set_book_hidden(
        &self,
        actor: i64,
        digest: &[u8; 32],
        team: i64,
        book: i64,
        hidden: bool,
    ) -> Result<(), TeamError> {
        if team <= 0 || book <= 0 {
            return Err(TeamError::Invalid);
        }
        let mut tx = self.live_transaction(actor, digest).await?;
        // Acquire the Team lock first, then re-read membership in a fresh
        // statement. Book ownership is verified after acquiring the Book lock.
        let locked: Option<i64> =
            sqlx::query_scalar("SELECT id FROM translation_teams WHERE id=$1 FOR UPDATE")
                .bind(team)
                .fetch_optional(&mut *tx)
                .await
                .map_err(unavailable)?;
        if locked.is_none() {
            return Err(TeamError::Missing);
        }
        let allowed: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM translation_teams t
             JOIN users owner ON owner.id=t.owner_user_id AND owner.account_state='active'
             WHERE t.id=$2 AND (t.owner_user_id=$1 OR EXISTS(
                 SELECT 1 FROM translation_team_members m
                 WHERE m.team_id=t.id AND m.user_id=$1)))",
        )
        .bind(actor)
        .bind(team)
        .fetch_one(&mut *tx)
        .await
        .map_err(unavailable)?;
        if !allowed {
            return Err(TeamError::Missing);
        }
        let owned: Option<i64> = sqlx::query_scalar(
            "SELECT b.id FROM books b
             WHERE b.id=$2 AND b.owner_user_id=$1 AND NOT b.is_deleted AND NOT b.admin_hold
               AND EXISTS(SELECT 1 FROM book_members m WHERE m.book_id=b.id
                 AND m.user_id=$1 AND m.role='owner' AND m.is_active)
             FOR UPDATE OF b",
        )
        .bind(actor)
        .bind(book)
        .fetch_optional(&mut *tx)
        .await
        .map_err(unavailable)?;
        if owned.is_none() {
            return Err(TeamError::Missing);
        }
        let changed = sqlx::query(
            "UPDATE translation_team_books SET team_hidden=$3,updated_at=now()
             WHERE team_id=$1 AND book_id=$2 AND is_active",
        )
        .bind(team)
        .bind(book)
        .bind(hidden)
        .execute(&mut *tx)
        .await
        .map_err(unavailable)?;
        if changed.rows_affected() != 1 {
            return Err(TeamError::Missing);
        }
        tx.commit().await.map_err(unavailable)
    }
}
