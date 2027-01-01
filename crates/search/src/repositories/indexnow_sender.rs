//! Global fenced provider lease. A 429 pauses the whole queue, not merely
//! the submitted URLs; no PostgreSQL connection is held across network I/O.
use super::{PgSearch, SearchError};
use crate::domain::indexnow::IndexNowResponse;

impl PgSearch {
    /// Extend the global quiet period. Never interrupt a leased submission,
    /// shorten provider backoff, enqueue a URL, or enable the sender.
    pub async fn indexnow_pause_hour(&self) -> Result<bool, SearchError> {
        if self.viewer_digest.is_some() {
            return Err(SearchError::Invalid);
        }
        let result = sqlx::query(
            "UPDATE seo_indexnow_sender
             SET next_attempt_at=GREATEST(next_attempt_at,clock_timestamp()+interval '1 hour')
             WHERE singleton AND (lease_until IS NULL OR lease_until<=clock_timestamp())",
        )
        .execute(&self.pool)
        .await
        .map_err(|_| SearchError::Unavailable)?;
        Ok(result.rows_affected() == 1)
    }

    pub async fn indexnow_acquire_sender(&self) -> Result<Option<i64>, SearchError> {
        if self.viewer_digest.is_some() {
            return Err(SearchError::Invalid);
        }
        sqlx::query_scalar(
            "UPDATE seo_indexnow_sender
             SET lease_epoch=lease_epoch+1,lease_until=clock_timestamp()+interval '60 seconds'
             WHERE singleton AND next_attempt_at<=clock_timestamp()
               AND (lease_until IS NULL OR lease_until<=clock_timestamp())
             RETURNING lease_epoch",
        )
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| SearchError::Unavailable)
    }

    pub async fn indexnow_sender_current(&self, epoch: i64) -> Result<bool, SearchError> {
        if self.viewer_digest.is_some() || epoch <= 0 {
            return Err(SearchError::Invalid);
        }
        // Leave enough lease time for the bounded provider call.
        sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM seo_indexnow_sender WHERE singleton
             AND lease_epoch=$1 AND lease_until>clock_timestamp()+interval '16 seconds')",
        )
        .bind(epoch)
        .fetch_one(&self.pool)
        .await
        .map_err(|_| SearchError::Unavailable)
    }

    /// Commit provider-wide cooldown before individual row acknowledgements.
    /// A crash after this commit may retry URL rows, but cannot skip the pause.
    /// Idle cycles preserve the last real provider outcome.
    pub async fn indexnow_release_sender(
        &self,
        epoch: i64,
        pause_seconds: i64,
        response: Option<IndexNowResponse>,
    ) -> Result<bool, SearchError> {
        if self.viewer_digest.is_some() || epoch <= 0 || !(30..=86_400).contains(&pause_seconds) {
            return Err(SearchError::Invalid);
        }
        let (outcome, status) = match response {
            None => (None, None),
            Some(IndexNowResponse::Accepted) => (Some("accepted"), Some(200)),
            Some(IndexNowResponse::KeyPending) => (Some("key_pending"), Some(202)),
            Some(IndexNowResponse::KeyUnavailable) => (Some("key_unavailable"), None),
            Some(IndexNowResponse::RetryAfter { status, .. }) => {
                (Some("retry"), status.map(i32::from))
            }
            Some(IndexNowResponse::Rejected(status)) => (Some("rejected"), Some(i32::from(status))),
        };
        let result = sqlx::query(
            "UPDATE seo_indexnow_sender
             SET lease_until=NULL,next_attempt_at=GREATEST(next_attempt_at,
                 clock_timestamp()+$2::bigint*interval '1 second'),
                 last_attempt_at=CASE WHEN $3::text IS NULL THEN last_attempt_at
                                      ELSE clock_timestamp() END,
                 last_outcome=COALESCE($3,last_outcome),
                 last_http_status=CASE WHEN $3 IS NULL THEN last_http_status ELSE $4 END
             WHERE singleton AND lease_epoch=$1 AND lease_until>clock_timestamp()",
        )
        .bind(epoch)
        .bind(pause_seconds)
        .bind(outcome)
        .bind(status)
        .execute(&self.pool)
        .await
        .map_err(|_| SearchError::Unavailable)?;
        Ok(result.rows_affected() == 1)
    }
}
