//! Bounded operator-only diagnostic facts. No URLs, keys or provider bodies.
use super::{PgSearch, SearchError};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IndexNowDiagnostics {
    pub pending_capped: i64,
    pub due_capped: i64,
    pub oldest_due_seconds: Option<i64>,
    /// i64::MAX represents an indefinite, fail-closed provider restriction.
    pub sender_pause_seconds: i64,
    pub last_http_status: Option<i32>,
    pub last_outcome: Option<String>,
}

impl PgSearch {
    /// Counts are capped at 1001, using the existing partial due index.
    /// A missing schema or singleton is unavailable, not an empty queue.
    /// Includes all persisted scopes, even currently disabled URL families.
    pub async fn indexnow_diagnostics(&self) -> Result<IndexNowDiagnostics, SearchError> {
        if self.viewer_digest.is_some()
            || self.catalog_age.is_some()
            || self.catalog_extra_json.is_some()
        {
            return Err(SearchError::Invalid);
        }
        let row: (i64, i64, Option<i64>, i64, Option<i32>, Option<String>) = sqlx::query_as(
            "SELECT
                 (SELECT count(*) FROM (SELECT 1 FROM seo_indexnow_urls
                    WHERE pending ORDER BY next_attempt_at,path LIMIT 1001) q),
                 (SELECT count(*) FROM (SELECT 1 FROM seo_indexnow_urls
                    WHERE pending AND next_attempt_at<=now()
                    ORDER BY next_attempt_at,path LIMIT 1001) q),
                 (SELECT floor(extract(epoch FROM now()-next_attempt_at))::bigint
                    FROM seo_indexnow_urls WHERE pending AND next_attempt_at<=now()
                    ORDER BY next_attempt_at,path LIMIT 1),
                 CASE WHEN (dispatch_pending AND (lease_until IS NULL OR lease_until<=now()))
                           OR next_attempt_at='infinity'::timestamptz
                      THEN 9223372036854775807::bigint
                      WHEN next_attempt_at<=now() THEN 0::bigint
                      ELSE ceil(extract(epoch FROM next_attempt_at-now()))::bigint END,
                 CASE WHEN dispatch_pending AND (lease_until IS NULL OR lease_until<=now())
                      THEN NULL ELSE last_http_status END,
                 CASE WHEN dispatch_pending AND (lease_until IS NULL OR lease_until<=now())
                      THEN 'uncertain' ELSE last_outcome END
             FROM seo_indexnow_sender WHERE singleton",
        )
        .fetch_one(&self.pool)
        .await
        .map_err(|_| SearchError::Unavailable)?;
        Ok(IndexNowDiagnostics {
            pending_capped: row.0,
            due_capped: row.1,
            oldest_due_seconds: row.2,
            sender_pause_seconds: row.3,
            last_http_status: row.4,
            last_outcome: row.5,
        })
    }
}
