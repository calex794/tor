//! TEAM-05A: private paged owner selection, and atomic compare-and-set batches.
use super::{
    assignment::{
        apply_owned_change, lock_owned_book, lock_teams, require_live, require_team_member,
    },
    db_error, PgTeamBooks, TeamAssignmentChange, TeamError,
};
use sqlx::{Postgres, Transaction};

pub const MAX_TEAM_BOOK_EDITS: usize = 40;

#[derive(Clone, Debug, Eq, PartialEq, sqlx::FromRow)]
pub struct TeamBookChoice {
    pub id: i64,
    pub title: String,
    pub current_team_id: Option<i64>,
    pub current_team_name: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq, sqlx::FromRow)]
pub struct TeamBookTeamOption {
    pub id: i64,
    pub name: String,
    pub eligible: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OwnedBookTeamOptions {
    pub current_team_id: Option<i64>,
    pub teams: Vec<TeamBookTeamOption>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TeamBookEdit {
    pub book_id: i64,
    pub was_selected: bool,
    pub selected: bool,
}

fn validated_edits(edits: &[TeamBookEdit]) -> Result<Vec<TeamBookEdit>, TeamError> {
    if edits.len() > MAX_TEAM_BOOK_EDITS || edits.iter().any(|edit| edit.book_id <= 0) {
        return Err(TeamError::Invalid);
    }
    let mut sorted = edits.to_vec();
    sorted.sort_unstable_by_key(|edit| edit.book_id);
    if sorted
        .windows(2)
        .any(|pair| pair[0].book_id == pair[1].book_id)
    {
        return Err(TeamError::Invalid);
    }
    Ok(sorted)
}

pub(super) async fn bounded(tx: &mut Transaction<'_, Postgres>) -> Result<(), TeamError> {
    sqlx::query("SET LOCAL statement_timeout = '2s'")
        .execute(&mut **tx)
        .await
        .map_err(db_error)?;
    sqlx::query("SET LOCAL lock_timeout = '500ms'")
        .execute(&mut **tx)
        .await
        .map_err(db_error)?;
    Ok(())
}

impl PgTeamBooks {
    /// All eligible own Books, including those currently linked elsewhere.
    /// No arbitrary global limit: descending ID keyset pagination.
    pub async fn owned_picker(
        &self,
        actor: i64,
        session_digest: &[u8; 32],
        team: i64,
        search: &str,
        before: Option<i64>,
        limit: i64,
    ) -> Result<Vec<TeamBookChoice>, TeamError> {
        if actor <= 0
            || team <= 0
            || !(1..=41).contains(&limit)
            || before.is_some_and(|id| id <= 0)
            || search.chars().count() > 200
            || search.chars().any(char::is_control)
        {
            return Err(TeamError::Invalid);
        }
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        bounded(&mut tx).await?;
        require_live(&mut tx, actor, session_digest).await?;
        lock_teams(&mut tx, &[team]).await?;
        require_team_member(&mut tx, actor, team).await?;
        let rows = sqlx::query_as::<_, TeamBookChoice>(
            "SELECT b.id,b.title,link.team_id AS current_team_id,
                    current_team.name AS current_team_name
             FROM books b
             JOIN book_members m ON m.book_id=b.id AND m.user_id=$1
               AND m.is_active AND m.role='owner'
             LEFT JOIN translation_team_books link ON link.book_id=b.id AND link.is_active
             LEFT JOIN translation_teams current_team ON current_team.id=link.team_id
             WHERE b.owner_user_id=$1 AND NOT b.is_deleted AND NOT b.admin_hold
               AND ($2::bigint IS NULL OR b.id<$2)
               AND ($3='' OR strpos(lower(b.title),lower($3))>0 OR b.id::text=$3)
             ORDER BY b.id DESC LIMIT $4",
        )
        .bind(actor)
        .bind(before)
        .bind(search.trim())
        .bind(limit)
        .fetch_all(&mut *tx)
        .await
        .map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(rows)
    }

    /// The Book properties tab uses the same canonical active association.
    /// An owner may withdraw an old association even if no longer eligible
    /// for that Team. A non-owner never receives this private option list.
    pub async fn owned_team_options(
        &self,
        actor: i64,
        session_digest: &[u8; 32],
        book_id: i64,
    ) -> Result<OwnedBookTeamOptions, TeamError> {
        if actor <= 0 || book_id <= 0 {
            return Err(TeamError::Invalid);
        }
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        bounded(&mut tx).await?;
        require_live(&mut tx, actor, session_digest).await?;
        lock_owned_book(&mut tx, actor, book_id).await?;
        let current_team_id: Option<i64> = sqlx::query_scalar(
            "SELECT team_id FROM translation_team_books WHERE book_id=$1 AND is_active",
        )
        .bind(book_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_error)?;
        let teams = sqlx::query_as::<_, TeamBookTeamOption>(
            "WITH choices AS (
                 SELECT t.id,t.name, (owner.account_state='active' AND
                     (t.owner_user_id=$1 OR EXISTS (
                        SELECT 1 FROM translation_team_members m
                        WHERE m.team_id=t.id AND m.user_id=$1))) AS eligible
                 FROM translation_teams t JOIN users owner ON owner.id=t.owner_user_id
             )
             SELECT id,name,eligible FROM choices
             WHERE eligible OR id=$2 ORDER BY lower(name),id",
        )
        .bind(actor)
        .bind(current_team_id)
        .fetch_all(&mut *tx)
        .await
        .map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        Ok(OwnedBookTeamOptions {
            current_team_id,
            teams,
        })
    }

    /// Save only submitted rows. The caller cannot request a transfer:
    /// false -> true expects no active Team, true -> false expects this
    /// Team. All changed rows are checked and committed together.
    pub async fn save_owned_picker(
        &self,
        actor: i64,
        session_digest: &[u8; 32],
        team: i64,
        edits: &[TeamBookEdit],
    ) -> Result<(), TeamError> {
        if actor <= 0 || team <= 0 {
            return Err(TeamError::Invalid);
        }
        let edits = validated_edits(edits)?;
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        bounded(&mut tx).await?;
        require_live(&mut tx, actor, session_digest).await?;
        lock_teams(&mut tx, &[team]).await?;
        require_team_member(&mut tx, actor, team).await?;
        // Never acquire another Team lock after a Book lock. Acquire all
        // edited Book locks in ascending order, matching single assignment.
        for edit in &edits {
            lock_owned_book(&mut tx, actor, edit.book_id).await?;
        }
        for edit in edits {
            apply_owned_change(
                &mut tx,
                actor,
                edit.book_id,
                TeamAssignmentChange {
                    expected_team_id: edit.was_selected.then_some(team),
                    target_team_id: edit.selected.then_some(team),
                    confirm_transfer: false,
                },
            )
            .await?;
        }
        tx.commit().await.map_err(db_error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_duplicate_or_unbounded_edits() {
        let edit = TeamBookEdit {
            book_id: 3,
            was_selected: false,
            selected: true,
        };
        assert_eq!(validated_edits(&[edit, edit]), Err(TeamError::Invalid));
        assert_eq!(
            validated_edits(&[TeamBookEdit { book_id: 0, ..edit }]),
            Err(TeamError::Invalid)
        );
        assert_eq!(validated_edits(&[edit; 41]), Err(TeamError::Invalid));
        assert_eq!(
            validated_edits(&[edit, TeamBookEdit { book_id: 2, ..edit }]).unwrap()[0].book_id,
            2
        );
    }
}
