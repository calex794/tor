//! Safe catalogue fallback plus a separately versioned optional metadata/manual model.
use super::discovery::{ACTOR_DISCOVERY_CTE, REC_CANDIDATES_CTE};
use super::*;
use crate::domain::feedback::{Feed, FeedItem, MAX_ITEMS};
use sqlx::Row;

impl PgRecommendations {
    /// Bounded catalogue fill for an active editorial home shelf. This is
    /// organic discovery, not a campaign, ticket, or reading-history model.
    pub async fn home_organic_fill(
        &self,
        viewer: Option<(i64, &[u8; 32])>,
        occupied: &[i64],
    ) -> Result<Vec<(i64, String)>, FeedbackError> {
        if occupied.len() > 40
            || occupied.iter().any(|id| *id <= 0)
            || viewer.is_some_and(|(actor, _)| actor <= 0)
        {
            return Err(FeedbackError::Invalid);
        }
        let limit = (40 - occupied.len()) as i64;
        if occupied.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        let topic_scope = self.topic_scope_cte().await?;
        let sql = format!(
            "{ACTOR_DISCOVERY_CTE}, {topic_scope}, {REC_CANDIDATES_CTE}
             SELECT b.id,b.title FROM rec_actor_candidates b
             WHERE NOT(b.id=ANY($2::bigint[]))
               AND ($1::bigint IS NULL OR EXISTS(
                   SELECT 1 FROM sessions s WHERE s.user_id=$1 AND s.token_hash=$4
                     AND s.revoked_at IS NULL AND s.expires_at>now()))
               AND NOT EXISTS(SELECT 1 FROM rec_book_preferences p
                 WHERE p.user_id=$1 AND p.book_id=b.id AND p.hidden AND p.expires_at>now())
             ORDER BY b.created_at DESC,b.id DESC LIMIT $3"
        );
        // SQL text interpolates only the static ACTOR_DISCOVERY_CTE; values stay bound.
        Ok(sqlx::query_as(sqlx::AssertSqlSafe(sql))
            .bind(viewer.map(|(actor, _)| actor))
            .bind(occupied)
            .bind(limit)
            .bind(viewer.map(|(_, digest)| digest.as_slice()))
            .fetch_all(&self.pool)
            .await?)
    }

    pub async fn feed(
        &self,
        actor: Option<i64>,
        seed: Option<i64>,
        limit: usize,
    ) -> Result<Feed, FeedbackError> {
        if !(1..=MAX_ITEMS).contains(&limit)
            || actor.is_some_and(|a| a <= 0)
            || seed.is_some_and(|a| a <= 0)
        {
            return Err(FeedbackError::Invalid);
        }
        if let Some(seed) = seed {
            match tokio::time::timeout(
                std::time::Duration::from_millis(400),
                self.contextual_feed(actor, seed, limit),
            )
            .await
            {
                Ok(Ok(Some(feed))) => return Ok(feed),
                Ok(Ok(None)) => {} // Visible seed, inactive or empty model.
                Ok(Err(FeedbackError::NotFound)) => return Err(FeedbackError::NotFound),
                // The optional policy or model may be locked. Catalogue fallback
                // still requires positive seed authorization without that storage.
                _ => self.require_visible_seed(actor, seed).await?,
            }
        }
        self.catalog_feed(actor, seed, &[], limit).await
    }

    async fn require_visible_seed(
        &self,
        actor: Option<i64>,
        seed: i64,
    ) -> Result<(), FeedbackError> {
        let sql = format!(
            "{ACTOR_DISCOVERY_CTE} SELECT EXISTS(SELECT 1 FROM rec_actor_books WHERE id=$2)"
        );
        let allowed: bool = sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
            .bind(actor)
            .bind(seed)
            .fetch_one(&self.pool)
            .await?;
        if !allowed {
            return Err(FeedbackError::NotFound);
        }
        Ok(())
    }

    /// HOME-V10 also reserves completed, ranking, active and continuation
    /// cards. Exclude the complete bounded reservation before catalogue LIMIT.
    pub async fn home_feed_excluding(
        &self,
        actor: Option<i64>,
        occupied: &[i64],
        limit: usize,
    ) -> Result<Feed, FeedbackError> {
        if occupied.len() > tor_contracts::recommendation::MAX_HOME_RESERVATIONS
            || occupied.iter().any(|&id| id <= 0)
            || actor.is_some_and(|id| id <= 0)
            || !(1..=MAX_ITEMS).contains(&limit)
        {
            return Err(FeedbackError::Invalid);
        }
        self.catalog_feed(actor, None, occupied, limit).await
    }

    async fn catalog_feed(
        &self,
        actor: Option<i64>,
        seed: Option<i64>,
        occupied: &[i64],
        limit: usize,
    ) -> Result<Feed, FeedbackError> {
        // The actor is used only for current discovery rights and explicit
        // exclusions. Their absence does not create a preference or REC scope.
        let topic_scope = self.topic_scope_cte().await?;
        let sql = format!(
            "{ACTOR_DISCOVERY_CTE}, {topic_scope}, {REC_CANDIDATES_CTE}
             SELECT b.id,b.title,
               (COALESCE(p.feedback_epoch,0)*$4+COALESCE(f.revision,0)) AS revision
             FROM rec_actor_candidates b
             LEFT JOIN rec_preference_accounts p ON p.user_id=$1
             LEFT JOIN rec_book_preferences f ON f.user_id=p.user_id AND f.book_id=b.id
             WHERE ($2::bigint IS NULL OR b.id<>$2)
               AND NOT (b.id=ANY($5::bigint[]))
               AND NOT(COALESCE(f.hidden,false) AND f.expires_at>now())
             ORDER BY b.created_at DESC,b.id DESC LIMIT $3"
        );
        // SQL text interpolates only the static ACTOR_DISCOVERY_CTE; values stay bound.
        let rows = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(actor)
            .bind(seed)
            .bind(i64::try_from(limit).map_err(|_| FeedbackError::Invalid)?)
            .bind(REVISION_STRIDE)
            .bind(occupied)
            .fetch_all(&self.pool)
            .await?;
        let mut items = Vec::new();
        for row in rows {
            items.push(FeedItem {
                book_id: row.try_get::<i64, _>("id")?.to_string(),
                title: row.try_get("title")?,
                source: "catalog".to_owned(),
                reason: "new_release".to_owned(),
                algorithm_version: "catalog_new_releases_v1",
                ticket: None,
                feedback_revision: actor
                    .map(|_| row.try_get::<i64, _>("revision"))
                    .transpose()?,
            });
        }
        Ok(Feed {
            items,
            generation_id: None,
            next_cursor: None,
            // Explicit hides and access checks remain account-specific. This
            // flag means there is no ranking based on personal reading history.
            personalized: false,
        })
    }
}
