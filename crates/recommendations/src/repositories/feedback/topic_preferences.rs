//! Live, session-scoped read and atomic compare-and-swap of explicit settings.
use super::PgRecommendations;
use crate::domain::{feedback::FeedbackError, topic_preferences::TopicPreferences};
use sqlx::Row;

const TOPIC_SCOPE_CTE: &str = r#"
rec_topic_scope AS MATERIALIZED (
    SELECT preferred_genres,preferred_tags,preferred_fandoms,
           excluded_genres,excluded_tags,excluded_fandoms,excluded_owner_ids
    FROM rec_topic_preferences WHERE user_id=$1
)
"#;

#[cfg(debug_assertions)]
const HISTORICAL_TOPIC_SCOPE_CTE: &str = r#"
rec_topic_scope AS (
    SELECT ARRAY[]::text[] AS preferred_genres,ARRAY[]::text[] AS preferred_tags,
           ARRAY[]::text[] AS preferred_fandoms,ARRAY[]::text[] AS excluded_genres,
           ARRAY[]::text[] AS excluded_tags,ARRAY[]::text[] AS excluded_fandoms,
           ARRAY[]::bigint[] AS excluded_owner_ids
    WHERE false
)
"#;

impl PgRecommendations {
    /// The release runtime always requires the installed topic schema. The
    /// existing frozen historical acceptance database predates HOME-05B1;
    /// only its exact, isolated debug fixture may use the old read projection.
    pub async fn topic_preferences_available(&self) -> Result<bool, FeedbackError> {
        #[cfg(debug_assertions)]
        if self.pool.connect_options().get_database() == Some("tor_ci_legacy_analytics") {
            let historical: bool = sqlx::query_scalar(
                "SELECT current_database()='tor_ci_legacy_analytics'
                   AND current_user='tor_app'
                   AND count(*)=203 AND bool_and(success)
                   AND count(*) FILTER (WHERE version<=202611163827)=192
                   AND max(version) FILTER (WHERE version<=202611163827)=202611163827
                   AND array_agg(version ORDER BY version) FILTER (WHERE version>202611163827)
                       =ARRAY[202999100310,202999100311,202999100312,202999100314,202999100834,202999219564,202999220207,
                              202999230102,202999230103,202999230104,202999230105]::bigint[]
                   AND to_regclass('public.rec_topic_preferences') IS NULL
                   AND to_regclass('public.rec_analytics_invalidations') IS NOT NULL
                   AND to_regclass('public.book_related_directed_links') IS NOT NULL
                   AND to_regclass('public.book_creator_promo') IS NOT NULL
                   AND to_regclass('public.book_ordinary_deletion_cancellations') IS NOT NULL
                   AND to_regprocedure('public.tor_book_direct_current_eligible(bigint,text,text,bigint,bigint)') IS NOT NULL
                   AND to_regprocedure('public.tor_book_current_free_decision(bigint,text,text,bigint,bigint,bytea,text)') IS NOT NULL
                   AND to_regprocedure('public.rec_retire_analytics_batch(integer)') IS NULL
                   AND NOT EXISTS(SELECT 1 FROM pg_trigger WHERE tgname='retired_collection_write_fence')
                   AND EXISTS(SELECT 1 FROM pg_constraint
                       WHERE conname='books_guest_read_rollout_closed'
                         AND conrelid='public.books'::regclass AND convalidated)
                 FROM public._sqlx_migrations",
            )
            .fetch_one(&self.pool)
            .await?;
            if !historical {
                return Err(FeedbackError::Unavailable);
            }
            return Ok(false);
        }
        Ok(true)
    }

    pub(super) async fn topic_scope_cte(&self) -> Result<&'static str, FeedbackError> {
        #[cfg(debug_assertions)]
        if !self.topic_preferences_available().await? {
            return Ok(HISTORICAL_TOPIC_SCOPE_CTE);
        }
        Ok(TOPIC_SCOPE_CTE)
    }

    pub async fn topic_preferences(
        &self,
        actor: i64,
        digest: &[u8; 32],
    ) -> Result<TopicPreferences, FeedbackError> {
        if actor <= 0 {
            return Err(FeedbackError::Invalid);
        }
        if !self.topic_preferences_available().await? {
            return Err(FeedbackError::Forbidden);
        }
        let row = sqlx::query(
            "SELECT COALESCE(p.revision,0) AS revision,
                    COALESCE(p.preferred_genres,ARRAY[]::text[]) AS preferred_genres,
                    COALESCE(p.preferred_tags,ARRAY[]::text[]) AS preferred_tags,
                    COALESCE(p.preferred_fandoms,ARRAY[]::text[]) AS preferred_fandoms,
                    COALESCE(p.excluded_genres,ARRAY[]::text[]) AS excluded_genres,
                    COALESCE(p.excluded_tags,ARRAY[]::text[]) AS excluded_tags,
                    COALESCE(p.excluded_fandoms,ARRAY[]::text[]) AS excluded_fandoms,
                    COALESCE(p.excluded_owner_ids,ARRAY[]::bigint[]) AS excluded_owner_ids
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
            excluded_owner_ids: row.try_get("excluded_owner_ids")?,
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
        if !self.topic_preferences_available().await? {
            return Err(FeedbackError::Forbidden);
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
               excluded_genres,excluded_tags,excluded_fandoms,excluded_owner_ids)
             VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9)
             ON CONFLICT(user_id) DO UPDATE SET revision=EXCLUDED.revision,
               preferred_genres=EXCLUDED.preferred_genres,
               preferred_tags=EXCLUDED.preferred_tags,
               preferred_fandoms=EXCLUDED.preferred_fandoms,
               excluded_genres=EXCLUDED.excluded_genres,
               excluded_tags=EXCLUDED.excluded_tags,
               excluded_fandoms=EXCLUDED.excluded_fandoms,
               excluded_owner_ids=EXCLUDED.excluded_owner_ids",
        )
        .bind(actor)
        .bind(next)
        .bind(&settings.preferred_genres)
        .bind(&settings.preferred_tags)
        .bind(&settings.preferred_fandoms)
        .bind(&settings.excluded_genres)
        .bind(&settings.excluded_tags)
        .bind(&settings.excluded_fandoms)
        .bind(&settings.excluded_owner_ids)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(next)
    }
}
