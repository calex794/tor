//! Explicit named Team publication and Book-owner attribution.
//! No roster, invitations, analytics, chapter grants or ACL writes.
use super::translation_teams::TeamError;
use sqlx::{PgPool, Postgres, Row, Transaction};

mod visibility;
pub use visibility::PublicTeamMember;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicTeamCard {
    pub id: i64,
    pub name: String,
    pub projects: Vec<(i64, String)>,
}

pub struct PublicationControls {
    pub team_public: Option<bool>,
    pub credits: Vec<(i64, String, bool, bool)>,
}

#[derive(Clone)]
pub struct PgTeamPublication {
    pool: PgPool,
}

fn unavailable(_: sqlx::Error) -> TeamError {
    TeamError::Unavailable
}

impl PgTeamPublication {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    async fn bounded_transaction(&self) -> Result<Transaction<'_, Postgres>, TeamError> {
        let mut tx = self.pool.begin().await.map_err(unavailable)?;
        sqlx::query("SET LOCAL statement_timeout = '500ms'")
            .execute(&mut *tx)
            .await
            .map_err(unavailable)?;
        sqlx::query("SET LOCAL lock_timeout = '400ms'")
            .execute(&mut *tx)
            .await
            .map_err(unavailable)?;
        Ok(tx)
    }

    async fn live_transaction(
        &self,
        actor: i64,
        digest: &[u8; 32],
    ) -> Result<Transaction<'_, Postgres>, TeamError> {
        if actor <= 0 {
            return Err(TeamError::Invalid);
        }
        let mut tx = self.bounded_transaction().await?;
        let live: Option<i64> = sqlx::query_scalar(
            "SELECT u.id FROM users u JOIN sessions s ON s.user_id=u.id
             WHERE u.id=$1 AND u.account_state='active' AND s.token_hash=$2::bytea
               AND s.revoked_at IS NULL AND s.expires_at>now() FOR SHARE OF u,s",
        )
        .bind(actor)
        .bind(digest.as_slice())
        .fetch_optional(&mut *tx)
        .await
        .map_err(unavailable)?;
        if live.is_none() {
            return Err(TeamError::Missing);
        }
        Ok(tx)
    }

    /// The Team owner may publish the name, never another person's credit.
    pub async fn set_team_public(
        &self,
        actor: i64,
        digest: &[u8; 32],
        team: i64,
        public: bool,
    ) -> Result<(), TeamError> {
        if team <= 0 {
            return Err(TeamError::Invalid);
        }
        let mut tx = self.live_transaction(actor, digest).await?;
        let result = sqlx::query(
            "UPDATE translation_teams SET public_profile_enabled=$3
             WHERE id=$2 AND owner_user_id=$1",
        )
        .bind(actor)
        .bind(team)
        .bind(public)
        .execute(&mut *tx)
        .await
        .map_err(unavailable)?;
        if result.rows_affected() != 1 {
            return Err(TeamError::Missing);
        }
        tx.commit().await.map_err(unavailable)
    }

    /// Book credit requires the actor's current canonical Book ownership
    /// AND active Team membership/link. Lock Team then Book as S028 does.
    pub async fn set_book_credit(
        &self,
        actor: i64,
        digest: &[u8; 32],
        team: i64,
        book: i64,
        public: bool,
    ) -> Result<(), TeamError> {
        if team <= 0 || book <= 0 {
            return Err(TeamError::Invalid);
        }
        let mut tx = self.live_transaction(actor, digest).await?;
        let allowed_team: Option<i64> = sqlx::query_scalar(
            "SELECT t.id FROM translation_teams t
             JOIN users owner ON owner.id=t.owner_user_id AND owner.account_state='active'
             WHERE t.id=$2 AND (t.owner_user_id=$1 OR EXISTS (
                 SELECT 1 FROM translation_team_members m
                 WHERE m.team_id=t.id AND m.user_id=$1)) FOR UPDATE OF t",
        )
        .bind(actor)
        .bind(team)
        .fetch_optional(&mut *tx)
        .await
        .map_err(unavailable)?;
        if allowed_team.is_none() {
            return Err(TeamError::Missing);
        }
        let owned_book: Option<i64> = sqlx::query_scalar(
            "SELECT b.id FROM books b
             WHERE b.id=$2 AND b.owner_user_id=$1 AND NOT b.is_deleted AND NOT b.admin_hold
               AND EXISTS (SELECT 1 FROM book_members m WHERE m.book_id=b.id
                   AND m.user_id=$1 AND m.role='owner' AND m.is_active)
             FOR UPDATE OF b",
        )
        .bind(actor)
        .bind(book)
        .fetch_optional(&mut *tx)
        .await
        .map_err(unavailable)?;
        if owned_book.is_none() {
            return Err(TeamError::Missing);
        }
        let result = sqlx::query(
            "UPDATE translation_team_books
             SET public_credit_owner_user_id=CASE WHEN $4 THEN $1 ELSE NULL END
             WHERE team_id=$2 AND book_id=$3 AND is_active",
        )
        .bind(actor)
        .bind(team)
        .bind(book)
        .bind(public)
        .execute(&mut *tx)
        .await
        .map_err(unavailable)?;
        if result.rows_affected() != 1 {
            return Err(TeamError::Missing);
        }
        tx.commit().await.map_err(unavailable)
    }

    /// Private controls expose only the Team-owner toggle and the actor's
    /// own current Book credits. No other member's publication preference.
    pub async fn controls(
        &self,
        actor: i64,
        digest: &[u8; 32],
        team: i64,
    ) -> Result<PublicationControls, TeamError> {
        let mut tx = self.bounded_transaction().await?;
        let rows = sqlx::query(
            "SELECT CASE WHEN t.owner_user_id=$1 THEN t.public_profile_enabled END AS team_public,
                    credits.book_id,credits.title,credits.public_credit,credits.team_hidden
             FROM translation_teams t
             JOIN users owner ON owner.id=t.owner_user_id AND owner.account_state='active'
             JOIN users u ON u.id=$1 AND u.account_state='active'
             JOIN sessions s ON s.user_id=u.id AND s.token_hash=$2::bytea
               AND s.revoked_at IS NULL AND s.expires_at>now()
             LEFT JOIN LATERAL (
                 SELECT b.id AS book_id,b.title,
                        COALESCE(tb.public_credit_owner_user_id=$1,FALSE) AS public_credit,
                        tb.team_hidden
                 FROM translation_team_books tb JOIN books b ON b.id=tb.book_id
                 WHERE tb.team_id=t.id AND tb.is_active AND b.owner_user_id=$1
                   AND NOT b.is_deleted AND NOT b.admin_hold
                   AND EXISTS (SELECT 1 FROM book_members m WHERE m.book_id=b.id
                       AND m.user_id=$1 AND m.role='owner' AND m.is_active)
                 ORDER BY tb.created_at DESC,b.id DESC LIMIT 100
             ) credits ON TRUE
             WHERE t.id=$3 AND (t.owner_user_id=$1 OR EXISTS (
                 SELECT 1 FROM translation_team_members m
                 WHERE m.team_id=t.id AND m.user_id=$1))",
        )
        .bind(actor)
        .bind(digest.as_slice())
        .bind(team)
        .fetch_all(&mut *tx)
        .await
        .map_err(unavailable)?;
        tx.commit().await.map_err(unavailable)?;
        let first = rows.first().ok_or(TeamError::Missing)?;
        let mut result = PublicationControls {
            team_public: first.try_get("team_public").map_err(unavailable)?,
            credits: Vec::new(),
        };
        for row in rows {
            if let Some(book) = row
                .try_get::<Option<i64>, _>("book_id")
                .map_err(unavailable)?
            {
                result.credits.push((
                    book,
                    row.try_get("title").map_err(unavailable)?,
                    row.try_get("public_credit").map_err(unavailable)?,
                    row.try_get("team_hidden").map_err(unavailable)?,
                ));
            }
        }
        Ok(result)
    }

    /// Public profile projection. Owner-published names are visible; a
    /// non-owner appears associated only via their own eligible public credit.
    /// No name from a closed Team or from private membership alone.
    pub async fn public_profile_cards(
        &self,
        recipient: i64,
        digest: Option<&[u8; 32]>,
    ) -> Result<Vec<PublicTeamCard>, TeamError> {
        if recipient <= 0 {
            return Err(TeamError::Invalid);
        }
        let mut tx = self.bounded_transaction().await?;
        let rows = sqlx::query_as::<_, (i64, String, Vec<i64>, Vec<String>)>(
            "WITH viewer AS MATERIALIZED (
                 SELECT u.id,u.adult_enabled FROM users u JOIN sessions s ON s.user_id=u.id
                 WHERE u.account_state='active' AND s.token_hash=$2::bytea
                   AND s.revoked_at IS NULL AND s.expires_at>now()
             ), candidates AS MATERIALIZED (
                 SELECT t.id,t.name,t.owner_user_id FROM translation_teams t
                 JOIN users owner ON owner.id=t.owner_user_id AND owner.account_state='active'
                 WHERE t.public_profile_enabled AND (t.owner_user_id=$1 OR EXISTS (
                     SELECT 1 FROM translation_team_books credit
                     WHERE credit.team_id=t.id AND credit.is_active AND NOT credit.team_hidden
                       AND credit.public_credit_owner_user_id=$1))
                 ORDER BY t.id DESC LIMIT 24
             )
             SELECT t.id,t.name,projects.ids,projects.titles
             FROM candidates t LEFT JOIN viewer v ON TRUE
             CROSS JOIN LATERAL (
                 SELECT COALESCE(array_agg(p.id ORDER BY p.id DESC),ARRAY[]::bigint[]) AS ids,
                        COALESCE(array_agg(p.title ORDER BY p.id DESC),ARRAY[]::text[]) AS titles
                 FROM (
                     SELECT b.id,b.title FROM translation_team_books tb
                     JOIN books b ON b.id=tb.book_id
                     JOIN users u ON u.id=b.owner_user_id AND u.account_state='active'
                     WHERE tb.team_id=t.id AND tb.is_active AND NOT tb.team_hidden
                       AND tb.public_credit_owner_user_id=b.owner_user_id
                       AND (t.owner_user_id=$1 OR b.owner_user_id=$1)
                       AND (t.owner_user_id=b.owner_user_id OR EXISTS (
                           SELECT 1 FROM translation_team_members m
                           WHERE m.team_id=t.id AND m.user_id=b.owner_user_id))
                       AND EXISTS (SELECT 1 FROM book_members bm WHERE bm.book_id=b.id
                           AND bm.user_id=b.owner_user_id AND bm.role='owner' AND bm.is_active)
                       AND b.visibility='public' AND b.visibility_status='active'
                       AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
                       AND NOT b.admin_hold AND NOT b.is_deleted
                       AND (b.access_level='basic' OR (b.access_level='adult' AND v.adult_enabled)
                           OR (b.access_level='pro_adult' AND EXISTS (
                               SELECT 1 FROM user_level_grants g WHERE g.user_id=v.id
                                 AND g.level='pro_adult' AND g.is_active)))
                     ORDER BY b.id DESC LIMIT 6
                 ) p
             ) projects
             WHERE t.owner_user_id=$1 OR cardinality(projects.ids)>0
             ORDER BY t.id DESC LIMIT 12",
        )
        .bind(recipient)
        .bind(digest.map(|value| value.as_slice()))
        .fetch_all(&mut *tx)
        .await
        .map_err(unavailable)?;
        tx.commit().await.map_err(unavailable)?;
        Ok(rows
            .into_iter()
            .map(|(id, name, ids, titles)| PublicTeamCard {
                id,
                name,
                projects: ids.into_iter().zip(titles).collect(),
            })
            .collect())
    }
}
