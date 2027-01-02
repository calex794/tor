//! Global fenced provider lease. A 429 pauses the whole queue, not merely
//! the submitted URLs; no PostgreSQL connection is held across network I/O.
use super::{PgSearch, SearchError};
use crate::domain::indexnow::IndexNowResponse;

// A finite delay of roughly 8,000 years covers the HTTP-date range.
// Larger decimal hints fail closed rather than overflowing an interval.
const MAX_FINITE_PROVIDER_PAUSE: u64 = 253_402_300_799;

impl PgSearch {
    /// Extend the global quiet period even during an existing lease. The
    /// reserved batch may finish; no subsequent lease can start until due.
    /// Never shorten provider backoff, enqueue a URL, or enable the sender.
    pub async fn indexnow_pause_hour(&self) -> Result<bool, SearchError> {
        if self.viewer_digest.is_some() {
            return Err(SearchError::Invalid);
        }
        let result = sqlx::query(
            "UPDATE seo_indexnow_sender
             SET next_attempt_at=GREATEST(next_attempt_at,clock_timestamp()+interval '1 hour'),
                 manual_pause_until=GREATEST(manual_pause_until,clock_timestamp()+interval '1 hour')
             WHERE singleton",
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
        // An expired in-flight lease is an unknown provider result. Recover
        // it once, atomically schedule the next probe, and return no lease
        // in that cycle. All assignments read the previous singleton state.
        sqlx::query_scalar::<_, Option<i64>>(
            "UPDATE seo_indexnow_sender
             SET lease_epoch=lease_epoch+1,
                 lease_until=CASE WHEN dispatch_pending THEN NULL
                                  ELSE clock_timestamp()+interval '60 seconds' END,
                 next_attempt_at=CASE WHEN dispatch_pending THEN GREATEST(
                   next_attempt_at,manual_pause_until,COALESCE(lease_until,clock_timestamp())+
                   (CASE uncertain_streak WHEN 0 THEN 3600 WHEN 1 THEN 21600
                    ELSE 86400 END)*interval '1 second') ELSE next_attempt_at END,
                 uncertain_streak=CASE WHEN dispatch_pending THEN LEAST(uncertain_streak+1,3)
                                       ELSE uncertain_streak END,
                 preflight_streak=CASE WHEN dispatch_pending THEN 0 ELSE preflight_streak END,
                 failure_since=CASE WHEN dispatch_pending THEN
                    COALESCE(failure_since,lease_until,clock_timestamp()) ELSE failure_since END,
                 last_attempt_at=CASE WHEN dispatch_pending THEN clock_timestamp()
                                      ELSE last_attempt_at END,
                 last_outcome=CASE WHEN dispatch_pending THEN 'retry' ELSE last_outcome END,
                 last_http_status=CASE WHEN dispatch_pending THEN NULL ELSE last_http_status END,
                 dispatch_pending=false
             WHERE singleton AND (dispatch_pending OR next_attempt_at<=clock_timestamp())
               AND (lease_until IS NULL OR lease_until<=clock_timestamp())
             RETURNING CASE WHEN lease_until IS NULL THEN NULL ELSE lease_epoch END",
        )
        .fetch_optional(&self.pool)
        .await
        .map(Option::flatten)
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

    /// Persist the uncertainty fence BEFORE invoking the transport. If the
    /// process dies or cannot observe a definitive response, expiration of
    /// the lease schedules a conservative recovery delay, not another POST.
    pub async fn indexnow_begin_submission(&self, epoch: i64) -> Result<bool, SearchError> {
        if self.viewer_digest.is_some() || epoch <= 0 {
            return Err(SearchError::Invalid);
        }
        let result = sqlx::query(
            "UPDATE seo_indexnow_sender SET dispatch_pending=true
             WHERE singleton AND lease_epoch=$1 AND NOT dispatch_pending
               AND lease_until>clock_timestamp()+interval '28 seconds'",
        )
        .bind(epoch)
        .execute(&self.pool)
        .await
        .map_err(|_| SearchError::Unavailable)?;
        Ok(result.rows_affected() == 1)
    }

    /// Commit provider-wide cooldown before individual row acknowledgements.
    /// A crash after this commit may retry URL rows, but cannot skip the pause.
    /// Idle cycles preserve the last real provider outcome and rate-limit streak.
    /// The caller's bounded minimum is independent of the full provider hint.
    pub async fn indexnow_release_sender(
        &self,
        epoch: i64,
        pause_seconds: i64,
        response: Option<IndexNowResponse>,
    ) -> Result<bool, SearchError> {
        if self.viewer_digest.is_some()
            || epoch <= 0
            || !(30..=86_400).contains(&pause_seconds)
            || matches!(
                response,
                Some(IndexNowResponse::RetryAfter { status: None, .. })
            )
        {
            return Err(SearchError::Invalid);
        }
        // NULL represents an unrepresentably long provider hint.
        let provider_seconds = match response {
            Some(IndexNowResponse::RetryAfter { seconds, .. }) => {
                if seconds > MAX_FINITE_PROVIDER_PAUSE {
                    None
                } else {
                    Some(seconds.max(60) as i64)
                }
            }
            _ => Some(0),
        };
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
             SET lease_until=NULL,dispatch_pending=false,next_attempt_at=GREATEST(next_attempt_at,
                 CASE WHEN $5::bigint IS NULL THEN 'infinity'::timestamptz
                 ELSE clock_timestamp()+GREATEST($2::bigint,$5::bigint,
                   CASE WHEN $3::text='retry' AND $4::integer=429
                     THEN LEAST(86400::bigint,60::bigint << LEAST(rate_limit_streak,11))
                     ELSE 0 END,
                   CASE WHEN $3::text='key_unavailable' THEN
                     CASE preflight_streak WHEN 0 THEN 60 WHEN 1 THEN 300
                       WHEN 2 THEN 900 WHEN 3 THEN 1800 ELSE 3600 END
                     ELSE 0 END)*interval '1 second' END),
                 preflight_streak=CASE WHEN $3::text='key_unavailable' THEN LEAST(preflight_streak+1,5)
                   WHEN $3::text IS NOT NULL THEN 0 ELSE preflight_streak END,
                 uncertain_streak=CASE WHEN $3::text='accepted' THEN 0 ELSE uncertain_streak END,
                 failure_since=CASE WHEN $3::text='accepted' THEN NULL
                   WHEN $3::text IS NOT NULL THEN COALESCE(failure_since,clock_timestamp())
                   ELSE failure_since END,
                 rate_limit_streak=CASE
                   WHEN $3::text='accepted' THEN 0
                   WHEN $3::text='retry' AND $4::integer=429
                     THEN LEAST(rate_limit_streak+1,12)
                   ELSE rate_limit_streak END,
                 last_attempt_at=CASE WHEN $3::text IS NULL THEN last_attempt_at
                                      ELSE clock_timestamp() END,
                 last_outcome=COALESCE($3,last_outcome),
                 last_http_status=CASE WHEN $3 IS NULL THEN last_http_status ELSE $4 END
             WHERE singleton AND lease_epoch=$1 AND lease_until>clock_timestamp()
               AND (dispatch_pending=($3::text IS NOT NULL)
                    OR ($3::text='key_unavailable' AND NOT dispatch_pending))",
        )
        .bind(epoch)
        .bind(pause_seconds)
        .bind(outcome)
        .bind(status)
        .bind(provider_seconds)
        .execute(&self.pool)
        .await
        .map_err(|_| SearchError::Unavailable)?;
        Ok(result.rows_affected() == 1)
    }
}
