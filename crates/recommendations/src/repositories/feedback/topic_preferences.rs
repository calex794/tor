//! Live, session-scoped read and atomic compare-and-swap of explicit settings.
use super::PgRecommendations;
use crate::domain::{feedback::FeedbackError, topic_preferences::TopicPreferences};
use sqlx::Row;

impl PgRecommendations {
    pub async fn topic_preferences(
        &self,
        actor: i64,
        digest: &[u8; 32],
    ) -> Result<TopicPreferences, FeedbackError> {
        if actor <= 0 {
            return Err(FeedbackError::Invalid);
        }
        let row = sqlx::query(
            "SELECT COALESCE(p.revision,0) AS revision,
                    COALESCE(p.preferred_genres,ARRAY[]::text[]) AS preferred_genres,
                    COALESCE(p.preferred_tags,ARRAY[]::text[]) AS preferred_tags,
                    COALESCE(p.preferred_fandoms,ARRAY[]::text[]) AS preferred_fandoms,
                    COALESCE(p.excluded_genres,ARRAY[]::text[]) AS excluded_genres,
                    COALESCE(p.excluded_tags,ARRAY[]::text[]) AS excluded_tags,
                    COALESCE(p.excluded_fandoms,ARRAY[]::text[]) AS excluded_fandoms
             FROM users u LEFT JOIN rec_topic_preferences p ON p.user_id=u.id
             WHERE u.id=$1 AND u.account_state='active'
               AND EXISTS(SELECT 1 FROM sessions s WHERE s.user_id=u.id
                 AND s.token_hash=$2 AND s.revoked_at IS NULL AND s.expires_at>now())",
        )
        .bind(actor)
        .bind(digest.as_slice())
        .fetch_optional(&self.pool)
        .await?
        .ok_or(FeedbackError::Forbidden)?;
        Ok(TopicPreferences {
            revision: row.try_get("revision")?,
            preferred_genres: row.try_get("preferred_genres")?,
            preferred_tags: row.try_get("preferred_tags")?,
            preferred_fandoms: row.try_get("preferred_fandoms")?,
            excluded_genres: row.try_get("excluded_genres")?,
            excluded_tags: row.try_get("excluded_tags")?,
            excluded_fandoms: row.try_get("excluded_fandoms")?,
        })
    }

    pub async fn save_topic_preferences(
        &self,
        actor: i64,
        digest: &[u8; 32],
        mut settings: TopicPreferences,
    ) -> Result<i64, FeedbackError> {
        if actor <= 0 {
            return Err(FeedbackError::Invalid);
        }
        settings.normalize()?;
        let mut tx = self.pool.begin().await?;
        sqlx::query("SET LOCAL lock_timeout='75ms'")
            .execute(&mut *tx)
            .await?;
        sqlx::query("SET LOCAL statement_timeout='500ms'")
            .execute(&mut *tx)
            .await?;
        // Serialize initial revision and updates; lock A before F.
        sqlx::query_scalar::<_, i64>(
            "SELECT id FROM users WHERE id=$1 AND account_state='active' FOR UPDATE",
        )
        .bind(actor)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(FeedbackError::Forbidden)?;
        sqlx::query_scalar::<_, i32>(
            "SELECT 1 FROM sessions WHERE user_id=$1 AND token_hash=$2
               AND revoked_at IS NULL AND expires_at>now() FOR SHARE",
        )
        .bind(actor)
        .bind(digest.as_slice())
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(FeedbackError::Forbidden)?;
        let current: Option<i64> =
            sqlx::query_scalar("SELECT revision FROM rec_topic_preferences WHERE user_id=$1")
                .bind(actor)
                .fetch_optional(&mut *tx)
                .await?;
        if current.unwrap_or(0) != settings.revision {
            return Err(FeedbackError::Conflict);
        }
        let next = settings.revision + 1;
        sqlx::query(
            "INSERT INTO rec_topic_preferences(user_id,revision,
               preferred_genres,preferred_tags,preferred_fandoms,
               excluded_genres,excluded_tags,excluded_fandoms)
             VALUES($1,$2,$3,$4,$5,$6,$7,$8)
             ON CONFLICT(user_id) DO UPDATE SET revision=EXCLUDED.revision,
               preferred_genres=EXCLUDED.preferred_genres,
               preferred_tags=EXCLUDED.preferred_tags,
               preferred_fandoms=EXCLUDED.preferred_fandoms,
               excluded_genres=EXCLUDED.excluded_genres,
               excluded_tags=EXCLUDED.excluded_tags,
               excluded_fandoms=EXCLUDED.excluded_fandoms",
        )
        .bind(actor)
        .bind(next)
        .bind(&settings.preferred_genres)
        .bind(&settings.preferred_tags)
        .bind(&settings.preferred_fandoms)
        .bind(&settings.excluded_genres)
        .bind(&settings.excluded_tags)
        .bind(&settings.excluded_fandoms)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(next)
    }
}
