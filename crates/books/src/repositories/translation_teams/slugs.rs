//! TEAM-02A: a shared canonical/historical slug registry.
//! Member-scoped resolution until the public projection is introduced.
use super::{db_error, PgTranslationTeams, TeamError};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TeamSlugMatch {
    pub team_id: i64,
    pub canonical_slug: String,
}

impl PgTranslationTeams {
    /// Resolve a current URL only for an active owner or joined member.
    pub async fn current_slug(&self, actor: i64, team_id: i64) -> Result<String, TeamError> {
        if actor <= 0 || team_id <= 0 {
            return Err(TeamError::Missing);
        }
        sqlx::query_scalar(
            "SELECT s.slug FROM translation_team_slugs s
             JOIN translation_teams t ON t.id=s.team_id
             JOIN users owner ON owner.id=t.owner_user_id AND owner.account_state='active'
             JOIN users actor ON actor.id=$1 AND actor.account_state='active'
             WHERE s.team_id=$2 AND s.is_current
               AND (t.owner_user_id=$1 OR EXISTS (
                   SELECT 1 FROM translation_team_members m
                   WHERE m.team_id=t.id AND m.user_id=$1
               ))",
        )
        .bind(actor)
        .bind(team_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_error)?
        .ok_or(TeamError::Missing)
    }

    /// All aliases resolve directly to the current address, never a chain.
    /// No public access is granted by possession of a slug.
    pub async fn resolve_member_slug(
        &self,
        actor: i64,
        slug: &str,
    ) -> Result<TeamSlugMatch, TeamError> {
        if actor <= 0 || slug.is_empty() || slug.len() > 64 {
            return Err(TeamError::Missing);
        }
        let (team_id, canonical_slug) = sqlx::query_as::<_, (i64, String)>(
            "SELECT t.id,current_slug.slug FROM translation_team_slugs requested
             JOIN translation_teams t ON t.id=requested.team_id
             JOIN translation_team_slugs current_slug
               ON current_slug.team_id=t.id AND current_slug.is_current
             JOIN users owner ON owner.id=t.owner_user_id AND owner.account_state='active'
             JOIN users actor ON actor.id=$1 AND actor.account_state='active'
             WHERE requested.slug=$2 AND (t.owner_user_id=$1 OR EXISTS (
                 SELECT 1 FROM translation_team_members m
                 WHERE m.team_id=t.id AND m.user_id=$1
             ))",
        )
        .bind(actor)
        .bind(slug)
        .fetch_optional(&self.pool)
        .await
        .map_err(db_error)?
        .ok_or(TeamError::Missing)?;
        Ok(TeamSlugMatch {
            team_id,
            canonical_slug,
        })
    }

    /// An owner may rename only the address, with a live session and an
    /// expected-current precondition. All previous addresses remain reserved.
    pub async fn set_slug(
        &self,
        actor: i64,
        digest: &[u8; 32],
        team_id: i64,
        expected: &str,
        desired: &str,
    ) -> Result<(), TeamError> {
        if actor <= 0
            || team_id <= 0
            || expected.is_empty()
            || expected.len() > 64
            || desired.is_empty()
            || desired.len() > 64
        {
            return Err(TeamError::Invalid);
        }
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
        let owned: Option<i64> = sqlx::query_scalar(
            "SELECT id FROM translation_teams
             WHERE id=$1 AND owner_user_id=$2 FOR UPDATE",
        )
        .bind(team_id)
        .bind(actor)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_error)?;
        if owned.is_none() {
            return Err(TeamError::Missing);
        }
        let valid: bool = sqlx::query_scalar("SELECT tor_team_slug_valid($1)")
            .bind(desired)
            .fetch_one(&mut *tx)
            .await
            .map_err(db_error)?;
        if !valid {
            return Err(TeamError::Invalid);
        }
        let current: String = sqlx::query_scalar(
            "SELECT slug FROM translation_team_slugs WHERE team_id=$1 AND is_current",
        )
        .bind(team_id)
        .fetch_one(&mut *tx)
        .await
        .map_err(db_error)?;
        if current != expected {
            return Err(TeamError::Conflict);
        }
        if current == desired {
            return tx.commit().await.map_err(db_error);
        }
        // Reject foreign reservations before taking the old slug row lock.
        // The unique key still arbitrates a concurrent claim of a new slug.
        let reserved: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM translation_team_slugs WHERE slug=$1)")
                .bind(desired)
                .fetch_one(&mut *tx)
                .await
                .map_err(db_error)?;
        // Even this Team's historical aliases remain retired: a cached
        // permanent redirect must never become part of a redirect loop.
        if reserved {
            return Err(TeamError::Conflict);
        }
        let retired = sqlx::query(
            "UPDATE translation_team_slugs SET is_current=FALSE
             WHERE team_id=$1 AND slug=$2 AND is_current",
        )
        .bind(team_id)
        .bind(expected)
        .execute(&mut *tx)
        .await
        .map_err(db_error)?;
        if retired.rows_affected() != 1 {
            return Err(TeamError::Conflict);
        }
        let claimed: Option<String> = sqlx::query_scalar(
            "INSERT INTO translation_team_slugs(slug,team_id) VALUES($1,$2)
             ON CONFLICT (slug) DO NOTHING
             RETURNING slug",
        )
        .bind(desired)
        .bind(team_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_error)?;
        claimed.ok_or(TeamError::Conflict)?;
        tx.commit().await.map_err(db_error)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, sqlx::FromRow)]
pub struct VisibleTeamAddress {
    pub team_id: i64,
    pub canonical_slug: String,
    pub name: String,
    pub description: String,
    pub published: bool,
    pub can_manage: bool,
    pub is_owner: bool,
}

impl PgTranslationTeams {
    /// Resolve current and retired addresses. Actor is the verified session
    /// identity; active membership is checked before nonpublic metadata.
    pub async fn resolve_visible_slug(
        &self,
        actor: Option<i64>,
        slug: &str,
    ) -> Result<VisibleTeamAddress, TeamError> {
        if slug.is_empty() || slug.len() > 64 {
            return Err(TeamError::Missing);
        }
        let mut tx = self.pool.begin().await.map_err(db_error)?;
        sqlx::query("SET LOCAL statement_timeout = '500ms'")
            .execute(&mut *tx)
            .await
            .map_err(db_error)?;
        let result = sqlx::query_as::<_, VisibleTeamAddress>(
            "WITH address AS (
                 SELECT t.id AS team_id,current_slug.slug AS canonical_slug,
                        t.name,t.description,t.public_profile_enabled AS published,
                        (viewer.id IS NOT NULL AND (t.owner_user_id=viewer.id OR EXISTS (
                            SELECT 1 FROM translation_team_members m
                            WHERE m.team_id=t.id AND m.user_id=viewer.id
                        ))) AS can_manage,
                        COALESCE(t.owner_user_id=viewer.id,FALSE) AS is_owner
                 FROM translation_team_slugs requested
                 JOIN translation_teams t ON t.id=requested.team_id
                 JOIN translation_team_slugs current_slug
                   ON current_slug.team_id=t.id AND current_slug.is_current
                 JOIN users owner ON owner.id=t.owner_user_id AND owner.account_state='active'
                 LEFT JOIN users viewer ON viewer.id=$1 AND viewer.account_state='active'
                 WHERE requested.slug=$2
             )
             SELECT team_id,canonical_slug,name,description,published,can_manage,is_owner
             FROM address WHERE published OR can_manage",
        )
        .bind(actor)
        .bind(slug)
        .fetch_optional(&mut *tx)
        .await
        .map_err(db_error)?;
        tx.commit().await.map_err(db_error)?;
        result.ok_or(TeamError::Missing)
    }
}
