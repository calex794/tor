//! Authoritative chapter producer for the durable IndexNow queue.
//! Reads metadata and exact verified body SHA, never body text or S3.
//! The caller owns baseline/event scheduling and the reviewed runtime scope.
use super::{
    indexnow_queue::UPSERT_PUBLIC,
    seo_chapter_evidence::{active_verified_from, CHAPTER_LASTMOD},
    PgSearch, SearchError,
};
use crate::domain::indexnow::{IndexNowPath, IndexNowScope};

pub(super) const SEMANTIC_FINGERPRINT: &str = "sha256(convert_to(jsonb_build_array(
    'public-reader-content-v1',c.id,b.id,c.title,c.chapter_no,b.title,
    b.lifecycle_status='completed',encode(evidence.body_sha256,'hex')
)::text,'UTF8'))";

impl PgSearch {
    /// Observe the live active chapter in one database statement. A new
    /// authoritative publication/change can notify; a baseline is silent.
    /// No caller-supplied hash or timestamp can stand in for the actual
    /// current edition. Storage placement, proof age and renderer generation
    /// do not participate in the semantic fingerprint.
    pub async fn indexnow_observe_verified_chapter(
        &self,
        scope: IndexNowScope,
        chapter_id: u64,
        notify: bool,
    ) -> Result<bool, SearchError> {
        if self.viewer_digest.is_some()
            || IndexNowPath::parse(&format!("/reader/{chapter_id}")).is_none()
        {
            return Err(SearchError::Invalid);
        }
        let Some(generation) = scope.chapter_generation() else {
            return Ok(false);
        };
        let id = i64::try_from(chapter_id).map_err(|_| SearchError::Invalid)?;
        let sql = format!(
            "WITH live AS MATERIALIZED (
                 SELECT '/reader/'||c.id::text AS path,
                        {SEMANTIC_FINGERPRINT} AS fingerprint,
                        {CHAPTER_LASTMOD} AS modified
                 {} AND c.id=$2
             )
             INSERT INTO seo_indexnow_urls(path,public_fingerprint,last_modified_at,pending)
             SELECT path,fingerprint,
                    CASE WHEN modified BETWEEN to_timestamp(1) AND now()
                         THEN modified END,$3
             FROM live WHERE true
             {UPSERT_PUBLIC}",
            active_verified_from("$1")
        );
        let result = sqlx::query(sqlx::AssertSqlSafe(sql))
            .bind(generation)
            .bind(id)
            .bind(notify)
            .execute(&self.pool)
            .await
            .map_err(|_| SearchError::Unavailable)?;
        Ok(result.rows_affected() == 1)
    }
}
