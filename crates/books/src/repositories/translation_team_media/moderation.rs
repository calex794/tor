//! Reviewer-bound read projection. The write transaction uses the same role guard.
use super::{unavailable, PgTeamMedia, TeamError, TeamMediaCandidate};
use sqlx::{Postgres, Transaction};

#[derive(Clone, Debug, Eq, PartialEq, sqlx::FromRow)]
pub struct TeamMediaReviewItem {
    pub id: i64,
    pub team_id: i64,
    pub kind: String,
    pub team_name: String,
}

pub(super) async fn reviewer(
    tx: &mut Transaction<'_, Postgres>,
    session: &[u8; 32],
) -> Result<i64, TeamError> {
    sqlx::query_scalar(
        "SELECT u.id FROM users u
         JOIN sessions s ON s.user_id=u.id AND s.token_hash=$1
           AND s.revoked_at IS NULL AND s.expires_at>now()
         JOIN account_roles role ON role.user_id=u.id
           AND role.role IN ('moderator','administrator') AND role.is_active
         WHERE u.account_state='active'
         ORDER BY (role.role='administrator') DESC LIMIT 1 FOR SHARE OF u,s,role",
    )
    .bind(session.as_slice())
    .fetch_optional(&mut **tx)
    .await
    .map_err(unavailable)?
    .ok_or(TeamError::Missing)
}

impl PgTeamMedia {
    pub async fn review_queue(
        &self,
        session: &[u8; 32],
        after: i64,
        limit: i64,
    ) -> Result<Vec<TeamMediaReviewItem>, TeamError> {
        if after < 0 || !(1..=41).contains(&limit) {
            return Err(TeamError::Invalid);
        }
        let mut tx = self.transaction().await?;
        let actor = reviewer(&mut tx, session).await?;
        let rows = sqlx::query_as::<_, TeamMediaReviewItem>(
            "SELECT c.id,c.team_id,c.kind,t.name AS team_name
             FROM translation_team_media_candidates c
             JOIN translation_teams t ON t.id=c.team_id
             JOIN users owner ON owner.id=t.owner_user_id AND owner.account_state='active'
             WHERE c.status='pending' AND c.id>$2
               AND t.owner_user_id<>$1 AND c.uploaded_by_user_id<>$1
               AND c.uploaded_by_user_id=t.owner_user_id
             ORDER BY c.id LIMIT $3",
        )
        .bind(actor)
        .bind(after)
        .bind(limit)
        .fetch_all(&mut *tx)
        .await
        .map_err(unavailable)?;
        tx.commit().await.map_err(unavailable)?;
        Ok(rows)
    }

    /// The candidate is selected by a live, independent reviewer. Recheck
    /// after object I/O; no generic storage object lookup is exposed.
    pub async fn review_candidate(
        &self,
        session: &[u8; 32],
        id: i64,
    ) -> Result<TeamMediaCandidate, TeamError> {
        if id <= 0 {
            return Err(TeamError::Invalid);
        }
        let mut tx = self.transaction().await?;
        let actor = reviewer(&mut tx, session).await?;
        let row = sqlx::query_as::<_, TeamMediaCandidate>(
            "SELECT c.id,c.team_id,c.kind,c.storage_key,c.sha256,c.size_bytes,c.status
             FROM translation_team_media_candidates c
             JOIN translation_teams t ON t.id=c.team_id
             JOIN users owner ON owner.id=t.owner_user_id AND owner.account_state='active'
             WHERE c.id=$2 AND c.status='pending'
               AND t.owner_user_id<>$1 AND c.uploaded_by_user_id<>$1
               AND c.uploaded_by_user_id=t.owner_user_id",
        )
        .bind(actor)
        .bind(id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(unavailable)?
        .ok_or(TeamError::Missing)?;
        tx.commit().await.map_err(unavailable)?;
        Ok(row)
    }
}
