//! Independent public Layer feedback. Does not read or modify paid terms,
//! balances, ledger rows, purchase facts, chapter bodies or entitlements.
use crate::domain::layer_feedback::{LayerComment, LayerFeedback, LayerRatingSummary};
use std::collections::BTreeMap;
use sqlx::{PgPool, Postgres, Row, Transaction};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeedbackError {
    Invalid,
    NotFound,
    Conflict,
    RateLimited,
    Unavailable,
}

impl From<sqlx::Error> for FeedbackError {
    fn from(_: sqlx::Error) -> Self {
        Self::Unavailable
    }
}

#[derive(Clone)]
pub struct PgLayerFeedback {
    pool: PgPool,
}

// These are static SQL fragments, never interpolated from request values.
// An invalid or expired session may read only the same BASIC public surface
// as a guest. Mutation methods separately require the exact actor/session.
macro_rules! viewer_sql {
    () => {
        "WITH viewer AS MATERIALIZED (
    SELECT u.id,u.adult_enabled FROM sessions s
    JOIN users u ON u.id=s.user_id AND u.account_state='active'
    WHERE s.token_hash=$2::bytea AND s.revoked_at IS NULL AND s.expires_at>now()
)"
    };
}

macro_rules! visible_sql {
    () => {
        "FROM commerce_layers l
    JOIN users owner ON owner.id=l.owner_user_id AND owner.account_state='active'
    JOIN commerce_layer_offers o ON o.id=l.current_offer_id AND o.layer_id=l.id
    LEFT JOIN viewer v ON TRUE
    WHERE l.id=$1 AND l.status='active' AND l.current_version_id IS NOT NULL
      AND EXISTS (
          SELECT 1 FROM commerce_layer_version_books vb JOIN books b ON b.id=vb.book_id
          WHERE vb.layer_version_id=l.current_version_id
            AND b.visibility='public' AND b.visibility_status='active'
            AND NOT b.admin_hold AND NOT b.is_deleted
            AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
            AND (b.access_level='basic' OR (b.access_level='adult' AND v.adult_enabled)
                 OR (b.access_level='pro_adult' AND EXISTS (
                     SELECT 1 FROM user_level_grants g WHERE g.user_id=v.id
                       AND g.level='pro_adult' AND g.is_active)))
      )"
    };
}

impl PgLayerFeedback {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    async fn transaction(&self) -> Result<Transaction<'_, Postgres>, FeedbackError> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("SET LOCAL statement_timeout = '750ms'")
            .execute(&mut *tx)
            .await?;
        sqlx::query("SET LOCAL lock_timeout = '500ms'")
            .execute(&mut *tx)
            .await?;
        Ok(tx)
    }

    /// One data statement for eligibility, rating and the last 50 comments.
    /// No secondary ungated comment read after a package is hidden.
    pub async fn read_public(
        &self,
        layer: i64,
        digest: Option<&[u8; 32]>,
    ) -> Result<LayerFeedback, FeedbackError> {
        if layer <= 0 {
            return Err(FeedbackError::Invalid);
        }
        let mut tx = self.transaction().await?;
        let statement = concat!(
            viewer_sql!(),
            ", visible AS MATERIALIZED (
                SELECT l.id,l.owner_user_id,v.id AS viewer_id ",
            visible_sql!(),
            "
             )
             SELECT p.viewer_id IS NOT NULL AS can_post,
                    ratings.rating_count,ratings.average_rating,
                    (SELECT r.score FROM commerce_layer_ratings r
                     WHERE r.layer_id=p.id AND r.user_id=p.viewer_id) AS viewer_rating,
                    comments.id,comments.author_name,comments.body,
                    comments.can_delete
             FROM visible p
             CROSS JOIN LATERAL (
                 SELECT count(*)::bigint AS rating_count,avg(r.score::float8) AS average_rating
                 FROM commerce_layer_ratings r WHERE r.layer_id=p.id
             ) ratings
             LEFT JOIN LATERAL (
                 SELECT c.id,
                        CASE WHEN strpos(lower(u.display_name),u.email_normalized)=0
                             THEN u.display_name ELSE 'Участник' END AS author_name,
                        c.body,
                        COALESCE(p.viewer_id=c.author_user_id OR
                                 p.viewer_id=p.owner_user_id,FALSE) AS can_delete
                 FROM commerce_layer_comments c
                 JOIN users u ON u.id=c.author_user_id AND u.account_state='active'
                 WHERE c.layer_id=p.id AND c.deleted_at IS NULL
                 ORDER BY c.id DESC LIMIT 50
             ) comments ON TRUE
             ORDER BY comments.id DESC NULLS LAST"
        );
        let rows = sqlx::query(statement)
            .bind(layer)
            .bind(digest.map(|value| value.as_slice()))
            .fetch_all(&mut *tx)
            .await?;
        tx.commit().await?;
        let first = rows.first().ok_or(FeedbackError::NotFound)?;
        let mut feedback = LayerFeedback {
            rating_count: first.try_get("rating_count")?,
            average_rating: first.try_get("average_rating")?,
            viewer_rating: first.try_get("viewer_rating")?,
            can_post: first.try_get("can_post")?,
            comments: Vec::new(),
        };
        for row in rows {
            if let Some(id) = row.try_get::<Option<i64>, _>("id")? {
                feedback.comments.push(LayerComment {
                    id,
                    author_name: row.try_get("author_name")?,
                    body: row.try_get("body")?,
                    can_delete: row.try_get("can_delete")?,
                });
            }
        }
        Ok(feedback)
    }

    /// One optional batch for at most 12 already selected public BASIC
    /// package cards. Missing votes have no row, not a synthetic zero.
    /// The caller retains its base cards if the optional query times out.
    pub async fn public_basic_summaries(
        &self,
        ids: &[i64],
    ) -> Result<BTreeMap<i64, LayerRatingSummary>, FeedbackError> {
        if ids.len() > 12 || ids.iter().any(|&id| id <= 0) {
            return Err(FeedbackError::Invalid);
        }
        if ids.is_empty() {
            return Ok(BTreeMap::new());
        }
        let mut tx = self.pool.begin().await?;
        sqlx::query("SET LOCAL statement_timeout = '30ms'")
            .execute(&mut *tx)
            .await?;
        let rows = sqlx::query(
            "WITH visible AS MATERIALIZED (
                 SELECT l.id FROM commerce_layers l
                 JOIN users u ON u.id=l.owner_user_id AND u.account_state='active'
                 JOIN commerce_layer_offers o ON o.id=l.current_offer_id AND o.layer_id=l.id
                 WHERE l.id=ANY($1::bigint[]) AND l.status='active'
                   AND EXISTS (
                       SELECT 1 FROM commerce_layer_version_books vb
                       JOIN books b ON b.id=vb.book_id
                       WHERE vb.layer_version_id=l.current_version_id
                         AND b.visibility='public' AND b.visibility_status='active'
                         AND b.access_level='basic' AND NOT b.admin_hold AND NOT b.is_deleted
                         AND b.lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
                   )
             )
             SELECT r.layer_id,count(*)::bigint AS rating_count,avg(r.score::float8) AS average_rating
             FROM visible l JOIN commerce_layer_ratings r ON r.layer_id=l.id
             GROUP BY r.layer_id",
        )
        .bind(ids)
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        rows.into_iter()
            .map(|row| {
                Ok((
                    row.try_get("layer_id")?,
                    LayerRatingSummary {
                        count: row.try_get("rating_count")?,
                        average: row.try_get("average_rating")?,
                    },
                ))
            })
            .collect::<Result<_, sqlx::Error>>()
            .map_err(FeedbackError::from)
    }

    // Lock the active actor (serializes per-account comment cap), live
    // session and package before writing. The age/catalogue predicate is
    // checked in the same transaction, not from stale HTML or a purchase.
    async fn guard(
        &self,
        actor: i64,
        digest: &[u8; 32],
        layer: i64,
    ) -> Result<(Transaction<'_, Postgres>, i64), FeedbackError> {
        if actor <= 0 || layer <= 0 {
            return Err(FeedbackError::Invalid);
        }
        let mut tx = self.transaction().await?;
        let live: Option<i64> = sqlx::query_scalar(
            "SELECT u.id FROM sessions s JOIN users u ON u.id=s.user_id
             WHERE u.id=$1 AND s.token_hash=$2::bytea AND u.account_state='active'
               AND s.revoked_at IS NULL AND s.expires_at>now()
             FOR UPDATE OF u FOR SHARE OF s",
        )
        .bind(actor)
        .bind(digest.as_slice())
        .fetch_optional(&mut *tx)
        .await?;
        if live.is_none() {
            return Err(FeedbackError::NotFound);
        }
        let statement = concat!(
            viewer_sql!(),
            " SELECT l.owner_user_id ",
            visible_sql!(),
            " AND v.id=$3 FOR SHARE OF l"
        );
        let owner: Option<i64> = sqlx::query_scalar(statement)
            .bind(layer)
            .bind(digest.as_slice())
            .bind(actor)
            .fetch_optional(&mut *tx)
            .await?;
        Ok((tx, owner.ok_or(FeedbackError::NotFound)?))
    }

    pub async fn save_rating(
        &self,
        actor: i64,
        digest: &[u8; 32],
        layer: i64,
        score: i16,
    ) -> Result<(), FeedbackError> {
        if !(1..=5).contains(&score) {
            return Err(FeedbackError::Invalid);
        }
        let (mut tx, _) = self.guard(actor, digest, layer).await?;
        sqlx::query(
            "INSERT INTO commerce_layer_ratings(layer_id,user_id,score)
             VALUES($1,$2,$3)
             ON CONFLICT(layer_id,user_id) DO UPDATE
             SET score=EXCLUDED.score,updated_at=clock_timestamp()
             WHERE commerce_layer_ratings.score IS DISTINCT FROM EXCLUDED.score",
        )
        .bind(layer)
        .bind(actor)
        .bind(score)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn add_comment(
        &self,
        actor: i64,
        digest: &[u8; 32],
        layer: i64,
        body: &str,
        request_key: &str,
    ) -> Result<i64, FeedbackError> {
        let body = body.trim();
        if body.is_empty()
            || body.chars().count() > 2000
            || body.contains('\0')
            || request_key.len() != 43
            || !request_key
                .bytes()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == b'-' || ch == b'_')
        {
            return Err(FeedbackError::Invalid);
        }
        let (mut tx, _) = self.guard(actor, digest, layer).await?;
        let prior = sqlx::query(
            "SELECT id,body,deleted_at IS NULL AS active
             FROM commerce_layer_comments
             WHERE layer_id=$1 AND author_user_id=$2 AND request_key=$3",
        )
        .bind(layer)
        .bind(actor)
        .bind(request_key)
        .fetch_optional(&mut *tx)
        .await?;
        if let Some(prior) = prior {
            if !prior.try_get::<bool, _>("active")? || prior.try_get::<String, _>("body")? != body {
                return Err(FeedbackError::Conflict);
            }
            let id = prior.try_get("id")?;
            tx.commit().await?;
            return Ok(id);
        }
        let recent: i64 = sqlx::query_scalar(
            "SELECT count(*)::bigint FROM (
                 SELECT 1 FROM commerce_layer_comments
                 WHERE author_user_id=$1
                   AND created_at>clock_timestamp()-INTERVAL '1 minute'
                 LIMIT 5
             ) recent",
        )
        .bind(actor)
        .fetch_one(&mut *tx)
        .await?;
        if recent >= 5 {
            return Err(FeedbackError::RateLimited);
        }
        let id = sqlx::query_scalar(
            "INSERT INTO commerce_layer_comments(layer_id,author_user_id,body,request_key)
             VALUES($1,$2,$3,$4) RETURNING id",
        )
        .bind(layer)
        .bind(actor)
        .bind(body)
        .bind(request_key)
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(id)
    }

    /// Only the author or package owner may soft-delete a visible comment.
    /// A replay of its old creation key cannot restore a moderated comment.
    pub async fn delete_comment(
        &self,
        actor: i64,
        digest: &[u8; 32],
        layer: i64,
        comment: i64,
    ) -> Result<(), FeedbackError> {
        if comment <= 0 {
            return Err(FeedbackError::Invalid);
        }
        let (mut tx, owner) = self.guard(actor, digest, layer).await?;
        let result = sqlx::query(
            "UPDATE commerce_layer_comments SET deleted_at=clock_timestamp()
             WHERE id=$1 AND layer_id=$2 AND deleted_at IS NULL
               AND (author_user_id=$3 OR $3=$4)",
        )
        .bind(comment)
        .bind(layer)
        .bind(actor)
        .bind(owner)
        .execute(&mut *tx)
        .await?;
        if result.rows_affected() != 1 {
            return Err(FeedbackError::NotFound);
        }
        tx.commit().await?;
        Ok(())
    }
}
