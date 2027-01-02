//! S028: private batch projection for reviewed Book owner Team assignment.
use super::{
    assignment::require_live, db_error, picker::bounded, PgTeamBooks, TeamBookChoice,
    TeamBookTeamOption, TeamError,
};
use std::collections::HashSet;

pub const MAX_OWNER_TEAM_BATCH: usize = 100;
pub const MAX_OWNER_TEAM_CHOICES: usize = 200;

#[derive(Debug)]
pub struct OwnedTeamBatchPreview {
    pub books: Vec<TeamBookChoice>,
    pub teams: Vec<TeamBookTeamOption>,
}

impl PgTeamBooks {
    /// Batch read only. The canonical assign_owned command separately checks
    /// the live session, target membership, owned Book and expected Team.
    pub async fn preview_owned_team_batch(
        &self,
        actor: i64,
        digest: &[u8; 32],
        ids: &[i64],
    ) -> Result<OwnedTeamBatchPreview, TeamError> {
        if actor <= 0
            || ids.is_empty()
            || ids.len() > MAX_OWNER_TEAM_BATCH
            || ids.iter().any(|id| *id <= 0)
            || ids.iter().copied().collect::<HashSet<_>>().len() != ids.len()
        {
            return Err(TeamError::Invalid);
        }
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        bounded(&mut tx).await?;
        require_live(&mut tx, actor, digest).await?;
        let books = sqlx::query_as::<_, TeamBookChoice>(
            "SELECT b.id,b.title,link.team_id AS current_team_id,
                    current_team.name AS current_team_name
             FROM unnest($2::BIGINT[]) WITH ORDINALITY AS wanted(id,ord)
             JOIN books b ON b.id=wanted.id
             LEFT JOIN translation_team_books link ON link.book_id=b.id AND link.is_active
             LEFT JOIN translation_teams current_team ON current_team.id=link.team_id
             WHERE b.owner_user_id=$1 AND NOT b.is_deleted AND NOT b.admin_hold
               AND EXISTS (SELECT 1 FROM book_members m WHERE m.book_id=b.id
                   AND m.user_id=$1 AND m.is_active AND m.role='owner')
             ORDER BY wanted.ord",
        )
        .bind(actor)
        .bind(ids)
        .fetch_all(&mut *tx)
        .await
        .map_err(db_error)?;
        let teams = sqlx::query_as::<_, TeamBookTeamOption>(
            "SELECT t.id,t.name,TRUE AS eligible
             FROM translation_teams t
             JOIN users owner ON owner.id=t.owner_user_id AND owner.account_state='active'
             WHERE t.owner_user_id=$1 OR EXISTS (
                 SELECT 1 FROM translation_team_members m
                 WHERE m.team_id=t.id AND m.user_id=$1)
             ORDER BY lower(t.name),t.id LIMIT $2",
        )
        .bind(actor)
        .bind((MAX_OWNER_TEAM_CHOICES + 1) as i64)
        .fetch_all(&mut *tx)
        .await
        .map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(OwnedTeamBatchPreview { books, teams })
    }
}
