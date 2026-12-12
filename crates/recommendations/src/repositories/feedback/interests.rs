//! Shared explicit-ranking interest extraction for chapter and home shelves.
use super::{
    discovery::{ACTOR_DISCOVERY_CTE, REC_CANDIDATES_CTE},
    PgRecommendations,
};
use crate::domain::feedback::FeedbackError;
use tor_contracts::recommendation::ReaderInterests;

// Bind $1 from the verified actor. The caller supplies rec_actor_books.
// A live hidden or no-longer-discoverable book cannot seed interests.
pub(super) const RANKED_INTERESTS_CTE: &str = r#"
    favored AS (
      SELECT book.genres,book.tags,book.fandoms
      FROM user_book_rank r
      JOIN rec_actor_candidates visible ON visible.id=r.book_id
      JOIN books book ON book.id=visible.id
      WHERE r.user_id=$1
        AND NOT EXISTS(SELECT 1 FROM rec_book_preferences p
          WHERE p.user_id=$1 AND p.book_id=r.book_id AND p.hidden AND p.expires_at>now())
      ORDER BY r.tier ASC,book.id ASC LIMIT 5
    ),
    explicit_topics AS (
      SELECT preferred_genres AS genres,preferred_tags AS tags,preferred_fandoms AS fandoms
      FROM rec_topic_scope
    ),
    topic_sources AS (
      SELECT * FROM favored UNION ALL SELECT * FROM explicit_topics
    ),
    interests AS (
      SELECT
        ARRAY(SELECT DISTINCT g.genre FROM topic_sources f
              CROSS JOIN LATERAL unnest(f.genres) AS g(genre)
              WHERE g.genre IS NOT NULL AND g.genre<>'' ORDER BY g.genre LIMIT 128) AS genres,
        ARRAY(SELECT DISTINCT t.tag FROM topic_sources f
              CROSS JOIN LATERAL unnest(f.tags) AS t(tag)
              WHERE t.tag IS NOT NULL AND t.tag<>'' ORDER BY t.tag LIMIT 128) AS tags,
        ARRAY(SELECT DISTINCT d.fandom FROM topic_sources f
              CROSS JOIN LATERAL unnest(f.fandoms) AS d(fandom)
              WHERE d.fandom IS NOT NULL AND d.fandom<>'' ORDER BY d.fandom LIMIT 128) AS fandoms
    )
"#;

impl PgRecommendations {
    /// Explicit choices and ranking only: no history, subject, ticket or new row.
    pub async fn reader_interests(
        &self,
        actor: i64,
        session_digest: &[u8; 32],
    ) -> Result<ReaderInterests, FeedbackError> {
        if actor <= 0 {
            return Err(FeedbackError::Invalid);
        }
        let topic_scope = self.topic_scope_cte().await?;
        let sql = format!(
            "{ACTOR_DISCOVERY_CTE}, {topic_scope}, {REC_CANDIDATES_CTE}, {RANKED_INTERESTS_CTE}
             SELECT genres,tags,fandoms FROM interests
             WHERE EXISTS(SELECT 1 FROM sessions s JOIN users u ON u.id=s.user_id
               WHERE s.user_id=$1 AND s.token_hash=$2 AND u.account_state='active'
                 AND s.revoked_at IS NULL AND s.expires_at>now())"
        );
        let (genres, tags, fandoms): (Vec<String>, Vec<String>, Vec<String>) =
            sqlx::query_as(sqlx::AssertSqlSafe(sql))
                .bind(actor)
                .bind(session_digest.as_slice())
                .fetch_optional(&self.pool)
                .await?
                .ok_or(FeedbackError::Forbidden)?;
        Ok(ReaderInterests::with_fandoms(genres, tags, fandoms))
    }
}
