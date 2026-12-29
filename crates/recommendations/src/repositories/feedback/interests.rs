//! Shared explicit-ranking interest extraction for chapter and home shelves.
use super::{
    discovery::{KEYED_ACTOR_DISCOVERY_CTE, REC_CANDIDATES_CTE},
    PgRecommendations,
};
use crate::domain::feedback::FeedbackError;
use tor_contracts::recommendation::ReaderInterests;

// Bind $1 from the verified actor. The caller supplies rec_actor_books.
// A live hidden or no-longer-discoverable book cannot seed interests.
macro_rules! ranked_interests_cte {
    ($join:literal) => {
        concat!(
            r#"
    favored AS (
      SELECT book.genres,book.tags,book.fandoms
      FROM user_book_rank r
"#,
            $join,
            r#"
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
"#
        )
    };
}

pub(super) const RANKED_INTERESTS_CTE: &str = ranked_interests_cte!(
    r#"
      JOIN rec_actor_candidates visible ON visible.id=r.book_id
      JOIN books book ON book.id=visible.id
"#
);

// Avoid constructing a million-row shared actor catalogue just to extract
// interests from the reader's own rank and bookmark keys.
const KEYED_RANKED_INTERESTS_CTE: &str = ranked_interests_cte!(
    r#"
      JOIN LATERAL (
        SELECT book.id,book.genres,book.tags,book.fandoms
        FROM rec_actor_candidates visible JOIN books book ON book.id=visible.id
        WHERE visible.id=r.book_id OFFSET 0
      ) book ON true
"#
);

// A ranked book contributes at most one vote for each of its distinct terms.
// Explicit choices have weight eight; five ranked seeds contribute at most
// five. The latest 20 explicit bookmarks contribute at most two per term.
// Keep the highest weights before truncation, not alphabetical winners.
const WEIGHTED_TERMS_CTE: &str = r#"
    recent_bookmarks AS MATERIALIZED (
      SELECT book_id FROM reader_library_items
      WHERE user_id=$1 ORDER BY id DESC LIMIT 20
    ),
    bookmark_sources AS (
      SELECT book.genres,book.tags,book.fandoms
      FROM recent_bookmarks l
      JOIN LATERAL (
        SELECT book.genres,book.tags,book.fandoms
        FROM rec_actor_candidates visible JOIN books book ON book.id=visible.id
        WHERE visible.id=l.book_id OFFSET 0
      ) book ON true
      WHERE NOT EXISTS(SELECT 1 FROM user_book_rank r
          WHERE r.user_id=$1 AND r.book_id=l.book_id)
        AND NOT EXISTS(SELECT 1 FROM rec_book_preferences p
          WHERE p.user_id=$1 AND p.book_id=l.book_id AND p.hidden AND p.expires_at>now())
    ),
    weighted_sources AS (
      SELECT genres,tags,fandoms,1 AS weight,false AS bookmark FROM favored
      UNION ALL
      SELECT genres,tags,fandoms,8,false FROM explicit_topics
      UNION ALL
      SELECT genres,tags,fandoms,1,true FROM bookmark_sources
    ),
    weighted_terms AS (
      SELECT item.kind,item.term,LEAST(8,
        COALESCE(SUM(s.weight) FILTER(WHERE NOT s.bookmark),0)
        +LEAST(2,COUNT(*) FILTER(WHERE s.bookmark)))::integer AS weight
      FROM weighted_sources s
      CROSS JOIN LATERAL (
        SELECT 'genre' AS kind,term FROM unnest(s.genres) AS g(term)
        UNION SELECT 'tag',term FROM unnest(s.tags) AS t(term)
        UNION SELECT 'fandom',term FROM unnest(s.fandoms) AS f(term)
      ) item
      WHERE item.term IS NOT NULL AND item.term<>''
      GROUP BY item.kind,item.term
    ),
    bounded_terms AS (
      SELECT kind,term,weight,
        row_number() OVER(PARTITION BY kind ORDER BY weight DESC,term) AS position
      FROM weighted_terms
    )
"#;

impl PgRecommendations {
    /// Explicit choices, ranking and bookmarks; no history, subject, ticket or new row.
    pub async fn reader_interests(
        &self,
        actor: i64,
        session_digest: &[u8; 32],
    ) -> Result<ReaderInterests, FeedbackError> {
        self.discovery_interests(actor, session_digest, None).await
    }

    pub(super) async fn discovery_interests(
        &self,
        actor: i64,
        session_digest: &[u8; 32],
        connection: Option<&mut sqlx::PgConnection>,
    ) -> Result<ReaderInterests, FeedbackError> {
        if actor <= 0 {
            return Err(FeedbackError::Invalid);
        }
        let topic_scope = self.topic_scope_cte().await?;
        let sql = format!(
            "{KEYED_ACTOR_DISCOVERY_CTE}, {topic_scope}, {REC_CANDIDATES_CTE}, {KEYED_RANKED_INTERESTS_CTE},
             {WEIGHTED_TERMS_CTE}
             SELECT w.kind,w.term,w.weight
             FROM (SELECT 1 WHERE EXISTS(
                 SELECT 1 FROM sessions s JOIN users u ON u.id=s.user_id
                 WHERE s.user_id=$1 AND s.token_hash=$2 AND u.account_state='active'
                   AND s.revoked_at IS NULL AND s.expires_at>now()
             )) authorized
             LEFT JOIN bounded_terms w ON w.position<=128"
        );
        let query = sqlx::query_as(sqlx::AssertSqlSafe(sql))
            .bind(actor)
            .bind(session_digest.as_slice());
        let rows: Vec<(Option<String>, Option<String>, Option<i32>)> = match connection {
            Some(conn) => query.fetch_all(conn).await?,
            None => query.fetch_all(&self.pool).await?,
        };
        if rows.is_empty() {
            return Err(FeedbackError::Forbidden);
        }
        let (mut genres, mut tags, mut fandoms) = (Vec::new(), Vec::new(), Vec::new());
        for (kind, term, weight) in rows {
            match (kind, term, weight) {
                (Some(kind), Some(term), Some(weight)) => {
                    let weight = u8::try_from(weight).map_err(|_| FeedbackError::Unavailable)?;
                    match kind.as_str() {
                        "genre" => genres.push((term, weight)),
                        "tag" => tags.push((term, weight)),
                        "fandom" => fandoms.push((term, weight)),
                        _ => return Err(FeedbackError::Unavailable),
                    }
                }
                (None, None, None) => {}
                _ => return Err(FeedbackError::Unavailable),
            }
        }
        Ok(ReaderInterests::with_weighted_topics(genres, tags, fandoms))
    }
}
