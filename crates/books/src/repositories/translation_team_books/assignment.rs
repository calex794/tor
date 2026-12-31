//! S028 / TEAM-01: one active Team association, independent of Book ownership.
use super::{db_error, PgTeamBooks, TeamError};
use sqlx::{Postgres, Transaction};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TeamAssignmentChange {
    pub expected_team_id: Option<i64>,
    pub target_team_id: Option<i64>,
    pub confirm_transfer: bool,
}

impl TeamAssignmentChange {
    pub fn validate(self) -> Result<(), TeamError> {
        if self.expected_team_id.is_some_and(|id| id <= 0)
            || self.target_team_id.is_some_and(|id| id <= 0)
            || (self.expected_team_id.is_some()
                && self.target_team_id.is_some()
                && self.expected_team_id != self.target_team_id
                && !self.confirm_transfer)
        {
            return Err(TeamError::Invalid);
        }
        Ok(())
    }
}

/// All Team mutations lock Team rows before a Book row. For a transfer,
/// acquire both Team locks in ID order, never in the direction of the move.
pub(super) async fn lock_teams(
    tx: &mut Transaction<'_, Postgres>,
    ids: &[i64],
) -> Result<(), TeamError> {
    if ids.is_empty() {
        return Ok(());
    }
    let found: Vec<i64> = sqlx::query_scalar(
        "SELECT id FROM translation_teams WHERE id=ANY($1::bigint[])
         ORDER BY id FOR UPDATE",
    )
    .bind(ids)
    .fetch_all(&mut **tx)
    .await
    .map_err(db_error)?;
    if found.as_slice() != ids {
        return Err(TeamError::Missing);
    }
    Ok(())
}

/// Read membership after the Team lock is acquired, rather than evaluating
/// a membership predicate in the locking statement's potentially old snapshot.
pub(super) async fn require_team_member(
    tx: &mut Transaction<'_, Postgres>,
    actor: i64,
    team_id: i64,
) -> Result<(), TeamError> {
    let allowed: bool = sqlx::query_scalar(
        "SELECT EXISTS (
             SELECT 1 FROM translation_teams t
             JOIN users owner ON owner.id=t.owner_user_id AND owner.account_state='active'
             JOIN users actor ON actor.id=$1 AND actor.account_state='active'
             WHERE t.id=$2 AND (t.owner_user_id=$1 OR EXISTS (
                 SELECT 1 FROM translation_team_members m
                 WHERE m.team_id=t.id AND m.user_id=$1
             )))",
    )
    .bind(actor)
    .bind(team_id)
    .fetch_one(&mut **tx)
    .await
    .map_err(db_error)?;
    if !allowed {
        return Err(TeamError::Missing);
    }
    Ok(())
}

pub(super) async fn lock_owned_book(
    tx: &mut Transaction<'_, Postgres>,
    actor: i64,
    book_id: i64,
) -> Result<(), TeamError> {
    let owned: Option<i64> = sqlx::query_scalar(
        "SELECT b.id FROM books b WHERE b.id=$1 AND b.owner_user_id=$2
           AND NOT b.is_deleted AND NOT b.admin_hold FOR UPDATE OF b",
    )
    .bind(book_id)
    .bind(actor)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db_error)?;
    if owned.is_none() {
        return Err(TeamError::Missing);
    }
    let active_owner: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM book_members m
         WHERE m.book_id=$1 AND m.user_id=$2 AND m.is_active AND m.role='owner')",
    )
    .bind(book_id)
    .bind(actor)
    .fetch_one(&mut **tx)
    .await
    .map_err(db_error)?;
    if !active_owner {
        return Err(TeamError::Missing);
    }
    Ok(())
}

/// Keep inactive historical rows; reactivation clears old public credit
/// through the existing publication trigger. Never silently move a Book.
async fn activate_link(
    tx: &mut Transaction<'_, Postgres>,
    actor: i64,
    team_id: i64,
    book_id: i64,
) -> Result<(), TeamError> {
    let inserted: Option<i64> = sqlx::query_scalar(
        "INSERT INTO translation_team_books(team_id,book_id,added_by_user_id)
         VALUES($1,$2,$3)
         ON CONFLICT(team_id,book_id) DO UPDATE
           SET is_active=TRUE,added_by_user_id=EXCLUDED.added_by_user_id,updated_at=now()
           WHERE NOT translation_team_books.is_active
         RETURNING book_id",
    )
    .bind(team_id)
    .bind(book_id)
    .bind(actor)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db_error)?;
    inserted.ok_or(TeamError::Conflict)?;
    Ok(())
}

pub(super) async fn require_live(
    tx: &mut Transaction<'_, Postgres>,
    actor: i64,
    session_digest: &[u8; 32],
) -> Result<(), TeamError> {
    let live: Option<i64> = sqlx::query_scalar(
        "SELECT u.id FROM users u JOIN sessions s ON s.user_id=u.id
         WHERE u.id=$1 AND u.account_state='active' AND s.token_hash=$2::bytea
           AND s.revoked_at IS NULL AND s.expires_at>now() FOR SHARE OF u,s",
    )
    .bind(actor)
    .bind(session_digest.as_slice())
    .fetch_optional(&mut **tx)
    .await
    .map_err(db_error)?;
    if live.is_none() {
        return Err(TeamError::Missing);
    }
    Ok(())
}

pub(super) async fn apply_owned_change(
    tx: &mut Transaction<'_, Postgres>,
    actor: i64,
    book_id: i64,
    change: TeamAssignmentChange,
) -> Result<(), TeamError> {
    let actual: Option<i64> = sqlx::query_scalar(
        "SELECT team_id FROM translation_team_books WHERE book_id=$1 AND is_active",
    )
    .bind(book_id)
    .fetch_optional(&mut **tx)
    .await
    .map_err(db_error)?;
    if actual != change.expected_team_id {
        return Err(TeamError::Conflict);
    }
    if let Some(target) = change.target_team_id {
        require_team_member(tx, actor, target).await?;
    }
    if actual == change.target_team_id {
        return Ok(());
    }
    if let Some(previous) = actual {
        let removed = sqlx::query(
            "UPDATE translation_team_books SET is_active=FALSE,updated_at=now()
             WHERE team_id=$1 AND book_id=$2 AND is_active",
        )
        .bind(previous)
        .bind(book_id)
        .execute(&mut **tx)
        .await
        .map_err(db_error)?;
        if removed.rows_affected() != 1 {
            return Err(TeamError::Conflict);
        }
    }
    if let Some(target) = change.target_team_id {
        activate_link(tx, actor, target, book_id).await?;
    }
    Ok(())
}

impl PgTeamBooks {
    /// Existing explicit attach (including legacy HTML). A second active
    /// association fails with Conflict, enforced independently by PostgreSQL.
    pub async fn attach(&self, actor: i64, team_id: i64, book_id: i64) -> Result<(), TeamError> {
        if actor <= 0 || team_id <= 0 || book_id <= 0 {
            return Err(TeamError::Invalid);
        }
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        Self::attach_in_transaction(&mut tx, actor, team_id, book_id).await?;
        tx.commit().await.map_err(db_error)
    }

    /// The same writer is used inside atomic Book creation.
    pub(in crate::repositories) async fn attach_in_transaction(
        tx: &mut Transaction<'_, Postgres>,
        actor: i64,
        team_id: i64,
        book_id: i64,
    ) -> Result<(), TeamError> {
        if actor <= 0 || team_id <= 0 || book_id <= 0 {
            return Err(TeamError::Invalid);
        }
        lock_teams(tx, &[team_id]).await?;
        require_team_member(tx, actor, team_id).await?;
        lock_owned_book(tx, actor, book_id).await?;
        activate_link(tx, actor, team_id, book_id).await
    }

    /// Canonical Book owner assignment/withdrawal with a live session and
    /// compare-and-set on the previous active Team. Does not grant Book ACL,
    /// change the owner, or write any financial or chapter history.
    pub async fn assign_owned(
        &self,
        actor: i64,
        session_digest: &[u8; 32],
        book_id: i64,
        change: TeamAssignmentChange,
    ) -> Result<(), TeamError> {
        if actor <= 0 || book_id <= 0 {
            return Err(TeamError::Invalid);
        }
        change.validate()?;
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        require_live(&mut tx, actor, session_digest).await?;

        let mut team_ids: Vec<i64> = [change.expected_team_id, change.target_team_id]
            .into_iter()
            .flatten()
            .collect();
        team_ids.sort_unstable();
        team_ids.dedup();
        lock_teams(&mut tx, &team_ids).await?;
        lock_owned_book(&mut tx, actor, book_id).await?;

        apply_owned_change(&mut tx, actor, book_id, change).await?;
        tx.commit().await.map_err(db_error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transfer_requires_explicit_confirmation_but_detach_does_not() {
        let mut change = TeamAssignmentChange {
            expected_team_id: Some(1),
            target_team_id: Some(2),
            confirm_transfer: false,
        };
        assert_eq!(change.validate(), Err(TeamError::Invalid));
        change.confirm_transfer = true;
        assert_eq!(change.validate(), Ok(()));
        change.target_team_id = None;
        change.confirm_transfer = false;
        assert_eq!(change.validate(), Ok(()));
        change.target_team_id = Some(0);
        assert_eq!(change.validate(), Err(TeamError::Invalid));
    }
}
