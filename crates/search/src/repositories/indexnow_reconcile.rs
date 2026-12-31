//! Durable chapter repair and committed-publication hints. No body or network.
//! A short DB transaction fences producers and commits cursor with queue rows.
use super::{
    indexnow_chapter_projection::SEMANTIC_FINGERPRINT,
    indexnow_queue::UPSERT_PUBLIC,
    seo_chapter_candidates::live_guest_chapter_from,
    seo_chapter_evidence::{active_verified_from, CHAPTER_LASTMOD},
    PgSearch, SearchError,
};
use crate::domain::indexnow::IndexNowScope;
use sqlx::{Postgres, Transaction};

const PAGE: i64 = 256;
const MAX_ID: i64 = 100_000_000;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct IndexNowRepairReport {
    pub after_id: i64,
    pub through_id: i64,
    pub changed: i64,
    pub withdrawn: i64,
    pub completed_pass: bool,
}

impl PgSearch {
    /// Baseline older URLs silently; changed known URLs and authoritative
    /// post-start changes become pending. A restart resumes the same pass.
    /// No receipt expiry or generation change alone can withdraw a URL.
    pub async fn indexnow_reconcile_chapters(
        &self,
        scope: IndexNowScope,
    ) -> Result<Option<IndexNowRepairReport>, SearchError> {
        let Some(generation) = scope.chapter_generation() else {
            return Ok(None);
        };
        let Some((mut tx, mut after, mut through)) =
            self.lock_indexnow_chapters(generation).await?
        else {
            return Ok(None);
        };
        if after == through {
            after = 0;
            through = sqlx::query_scalar(
                "SELECT GREATEST(COALESCE((SELECT MAX(id) FROM chapters),0),
                    COALESCE((SELECT MAX(numeric_id) FROM seo_indexnow_urls
                              WHERE path LIKE '/reader/%'),0))",
            )
            .fetch_one(&mut *tx)
            .await
            .map_err(|_| SearchError::Unavailable)?;
            if through > MAX_ID {
                return Err(SearchError::Unavailable);
            }
        }
        // Merge two bounded keyset reads. Known deleted chapters are still
        // visited, and numeric gaps do not require thousands of empty pages.
        let next: i64 = sqlx::query_scalar(
            "SELECT CASE WHEN count(*)<$3 THEN $2 ELSE MAX(id) END FROM (
                SELECT id FROM (
                    (SELECT id FROM chapters WHERE id>$1 AND id<=$2 ORDER BY id LIMIT $3)
                    UNION
                    (SELECT numeric_id AS id FROM seo_indexnow_urls
                     WHERE path LIKE '/reader/%' AND numeric_id>$1 AND numeric_id<=$2
                     ORDER BY numeric_id LIMIT $3)
                ) candidates ORDER BY id LIMIT $3
             ) page",
        )
        .bind(after)
        .bind(through)
        .bind(PAGE)
        .fetch_one(&mut *tx)
        .await
        .map_err(|_| SearchError::Unavailable)?;
        let (changed, withdrawn) = project_chapter_range(&mut tx, generation, after, next).await?;
        let completed = next == through;
        sqlx::query(
            "UPDATE seo_indexnow_checkpoint
             SET after_id=$1,through_id=$2,completed_passes=completed_passes+$3
             WHERE family='chapter'",
        )
        .bind(next)
        .bind(through)
        .bind(i64::from(completed))
        .execute(&mut *tx)
        .await
        .map_err(|_| SearchError::Unavailable)?;
        tx.commit().await.map_err(|_| SearchError::Unavailable)?;
        Ok(Some(IndexNowRepairReport {
            after_id: next,
            through_id: through,
            changed,
            withdrawn,
            completed_pass: completed,
        }))
    }

    /// The existing ChapterPublished outbox cursor supplies an exact hint,
    /// never a public-access grant. The full repair pass covers missed hints.
    pub async fn indexnow_reconcile_chapter_hint(
        &self,
        scope: IndexNowScope,
        chapter_id: u64,
    ) -> Result<Option<IndexNowRepairReport>, SearchError> {
        let Some(generation) = scope.chapter_generation() else {
            return Ok(None);
        };
        let id = i64::try_from(chapter_id).map_err(|_| SearchError::Invalid)?;
        if !(1..=MAX_ID).contains(&id) {
            return Err(SearchError::Invalid);
        }
        let Some((mut tx, after, through)) = self.lock_indexnow_chapters(generation).await? else {
            return Ok(None);
        };
        let (changed, withdrawn) = project_chapter_range(&mut tx, generation, id - 1, id).await?;
        tx.commit().await.map_err(|_| SearchError::Unavailable)?;
        Ok(Some(IndexNowRepairReport {
            after_id: after,
            through_id: through,
            changed,
            withdrawn,
            completed_pass: false,
        }))
    }

    async fn lock_indexnow_chapters(
        &self,
        generation: i64,
    ) -> Result<Option<(Transaction<'_, Postgres>, i64, i64)>, SearchError> {
        if self.viewer_digest.is_some()
            || self.catalog_age.is_some()
            || self.catalog_extra_json.is_some()
            || generation <= 0
        {
            return Err(SearchError::Invalid);
        }
        let mut tx = self
            .pool
            .begin()
            .await
            .map_err(|_| SearchError::Unavailable)?;
        sqlx::query("SET LOCAL statement_timeout='3s'")
            .execute(&mut *tx)
            .await
            .map_err(|_| SearchError::Unavailable)?;
        sqlx::query("SET LOCAL lock_timeout='250ms'")
            .execute(&mut *tx)
            .await
            .map_err(|_| SearchError::Unavailable)?;
        sqlx::query("SET LOCAL jit=off")
            .execute(&mut *tx)
            .await
            .map_err(|_| SearchError::Unavailable)?;
        let active: Option<i64> = sqlx::query_scalar(
            "SELECT active_generation FROM seo_chapter_rollout WHERE singleton FOR SHARE",
        )
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| SearchError::Unavailable)?;
        if active.is_some_and(|active| active != generation) {
            return Ok(None);
        }
        sqlx::query(
            "INSERT INTO seo_indexnow_checkpoint(family) VALUES('chapter')
             ON CONFLICT(family) DO NOTHING",
        )
        .execute(&mut *tx)
        .await
        .map_err(|_| SearchError::Unavailable)?;
        let cursor: Option<(i64, i64)> = sqlx::query_as(
            "SELECT after_id,through_id FROM seo_indexnow_checkpoint
             WHERE family='chapter' FOR UPDATE SKIP LOCKED",
        )
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| SearchError::Unavailable)?;
        Ok(cursor.map(|(after, through)| (tx, after, through)))
    }
}

async fn project_chapter_range(
    tx: &mut Transaction<'_, Postgres>,
    generation: i64,
    after: i64,
    through: i64,
) -> Result<(i64, i64), SearchError> {
    // All reads use one statement snapshot. Verified and withdrawn sets are
    // disjoint. A missing proof is not a negative live-access decision.
    // The outbox and the repair pass use this same atomic projection.
    let verified = active_verified_from("$1");
    let live = live_guest_chapter_from("");
    let sql = format!(
        "WITH active AS MATERIALIZED (
            SELECT NOT EXISTS(SELECT 1 FROM seo_chapter_rollout
                              WHERE singleton AND active_generation<>$1) AS ok
         ), history AS MATERIALIZED (
            SELECT path,numeric_id FROM seo_indexnow_urls
            WHERE path LIKE '/reader/%' AND numeric_id>$2 AND numeric_id<=$3
         ), eligible AS MATERIALIZED (
            SELECT '/reader/'||c.id::text AS path,
                   {SEMANTIC_FINGERPRINT} AS fingerprint,
                   {CHAPTER_LASTMOD} AS modified
            {verified} AND c.id>$2 AND c.id<=$3 AND (SELECT ok FROM active)
         ), changed AS (
            INSERT INTO seo_indexnow_urls(path,public_fingerprint,last_modified_at,pending)
            SELECT e.path,e.fingerprint,
                   CASE WHEN e.modified BETWEEN to_timestamp(1) AND now()
                        THEN e.modified END,
                   (h.path IS NOT NULL OR COALESCE(e.modified >=
                      (SELECT started_at FROM seo_indexnow_checkpoint
                       WHERE family='chapter') AND e.modified<=now(),false))
            FROM eligible e LEFT JOIN history h ON h.path=e.path
            WHERE true ORDER BY e.path
            {UPSERT_PUBLIC}
            RETURNING path
         ), withdrawn AS (
            UPDATE seo_indexnow_urls state
            SET public_fingerprint=NULL,last_modified_at=NULL,revision=revision+1,
                pending=true,next_attempt_at=clock_timestamp(),attempts=0,lease_until=NULL
            FROM history h
            WHERE state.path=h.path AND state.public_fingerprint IS NOT NULL
              AND (SELECT ok FROM active)
              AND NOT EXISTS(SELECT 1 {live} AND c.id=h.numeric_id)
            RETURNING state.path
         )
         SELECT (SELECT count(*) FROM changed),(SELECT count(*) FROM withdrawn)"
    );
    sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(generation)
        .bind(after)
        .bind(through)
        .fetch_one(&mut **tx)
        .await
        .map_err(|_| SearchError::Unavailable)
}
