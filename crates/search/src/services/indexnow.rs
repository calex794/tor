//! Bounded IndexNow delivery cycle. H supplies a reviewed runtime scope.
//! Production startup must remain opt-in; this module does not start a task.
use crate::{
    domain::indexnow::{IndexNowPath, IndexNowResponse, IndexNowScope},
    PgSearch, SearchError,
};
use async_trait::async_trait;
use std::time::Duration;

const CYCLE_BATCH: usize = 32;

/// Only the dispatcher can construct a permit after the durable POST fence.
/// The transport's ordinary submit method retains its ownership preflight.
pub struct SubmissionPermit {
    _private: (),
}

#[async_trait]
pub trait IndexNowTransport: Send + Sync {
    async fn preflight(&self) -> bool {
        true
    }

    async fn submit(&self, paths: &[IndexNowPath]) -> Result<IndexNowResponse, SearchError>;

    async fn submit_preflighted(
        &self,
        paths: &[IndexNowPath],
        _permit: SubmissionPermit,
    ) -> Result<IndexNowResponse, SearchError> {
        self.submit(paths).await
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct IndexNowDispatchReport {
    pub claimed: usize,
    pub deferred: usize,
    pub submitted: usize,
    pub settled: usize,
    pub stale: usize,
    pub response: Option<IndexNowResponse>,
}

// Per-URL retry remains bounded; the sender separately preserves the full
// Retry-After and its own rate-limit streak.
fn retry_seconds(response: IndexNowResponse, attempts: i64) -> Option<i64> {
    let exponent = u32::try_from(attempts.saturating_sub(1).clamp(0, 10)).unwrap_or(0);
    let backoff = 60_i64.saturating_mul(1_i64 << exponent).min(86_400);
    match response {
        IndexNowResponse::Accepted => None,
        IndexNowResponse::KeyPending | IndexNowResponse::KeyUnavailable => Some(backoff.max(900)),
        IndexNowResponse::RetryAfter { seconds, .. } => {
            Some(backoff.max(i64::try_from(seconds.clamp(60, 86_400)).unwrap_or(86_400)))
        }
        IndexNowResponse::Rejected(_) => Some(86_400),
    }
}

/// One lease, one small batch, at most one external request. The 45-second
/// deadline is shorter than both leases. A lost provider outcome leaves work
/// pending behind the durable, automatically recovered submission fence.
pub async fn dispatch_one(
    search: &PgSearch,
    provider: &dyn IndexNowTransport,
    scope: IndexNowScope,
) -> Result<IndexNowDispatchReport, SearchError> {
    if !scope.books_enabled() {
        return Ok(IndexNowDispatchReport::default());
    }
    let Some(epoch) =
        tokio::time::timeout(Duration::from_secs(4), search.indexnow_acquire_sender())
            .await
            .map_err(|_| SearchError::Unavailable)??
    else {
        return Ok(IndexNowDispatchReport::default());
    };
    tokio::time::timeout(
        Duration::from_secs(45),
        dispatch_leased(search, provider, scope, epoch),
    )
    .await
    .map_err(|_| SearchError::Unavailable)?
}

async fn dispatch_leased(
    search: &PgSearch,
    provider: &dyn IndexNowTransport,
    scope: IndexNowScope,
    epoch: i64,
) -> Result<IndexNowDispatchReport, SearchError> {
    // Reserve enough of the 45-second cycle for POST and bounded receipt
    // persistence. Do not start a provider request after slow preparation.
    let preparation_deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    let claims = search.indexnow_claim(scope, epoch, CYCLE_BATCH).await?;
    let mut report = IndexNowDispatchReport {
        claimed: claims.len(),
        ..Default::default()
    };
    let flags = search
        .indexnow_claims_current(&claims, scope, epoch)
        .await?;
    let mut current = Vec::new();
    let mut deferred = Vec::new();
    for (claim, allowed) in claims.into_iter().zip(flags) {
        if allowed {
            current.push(claim);
        } else {
            deferred.push(claim);
        }
    }
    report.deferred = deferred.len();
    let postponed = search.indexnow_finish_batch(&deferred, Some(60)).await?;
    report.stale += deferred.len() - postponed;
    if current.is_empty() {
        if !search.indexnow_release_sender(epoch, 30, None).await? {
            return Err(SearchError::Unavailable);
        }
        return Ok(report);
    }
    // Ownership/key failure proves no provider POST occurred. Its independent
    // short backoff must not consume the more conservative unknown-POST budget.
    if !tokio::time::timeout(Duration::from_secs(5), provider.preflight())
        .await
        .unwrap_or(false)
    {
        if !search
            .indexnow_release_sender(epoch, 60, Some(IndexNowResponse::KeyUnavailable))
            .await?
        {
            return Err(SearchError::Unavailable);
        }
        report.response = Some(IndexNowResponse::KeyUnavailable);
        report.settled = search.indexnow_finish_batch(&current, Some(60)).await?;
        report.stale += current.len() - report.settled;
        return Ok(report);
    }
    if tokio::time::Instant::now() >= preparation_deadline
        || !tokio::time::timeout_at(
            preparation_deadline,
            search.indexnow_begin_submission(epoch),
        )
        .await
        .map_err(|_| SearchError::Unavailable)??
    {
        return Err(SearchError::Unavailable);
    }
    let paths: Vec<_> = current.iter().map(|claim| claim.path.clone()).collect();
    // A lost response may have contained an arbitrarily long Retry-After.
    // Leave the durable fence in place; recovery after expiry schedules
    // one conservative probe, never claims the lost header was preserved.
    let response = match tokio::time::timeout(
        Duration::from_secs(15),
        provider.submit_preflighted(&paths, SubmissionPermit { _private: () }),
    )
    .await
    {
        Ok(Ok(IndexNowResponse::RetryAfter { status: None, .. })) => {
            return Err(SearchError::Unavailable);
        }
        Ok(Ok(response)) => response,
        _ => return Err(SearchError::Unavailable),
    };
    let attempts = current
        .iter()
        .map(|claim| claim.attempts)
        .max()
        .unwrap_or(1);
    let retry = retry_seconds(response, attempts);
    report.response = Some(response);
    report.submitted = if response == IndexNowResponse::KeyUnavailable {
        0
    } else {
        paths.len()
    };
    // Global pause is durable before per-URL settlement; no external request
    // occurs from a second worker simply because another URL is due.
    // A rate limit applies to the provider, not the age of an individual URL.
    // Other outcomes retain their existing bounded retry policy.
    let sender_minimum = if matches!(
        response,
        IndexNowResponse::RetryAfter {
            status: Some(429),
            ..
        }
    ) {
        60
    } else {
        retry.unwrap_or(30)
    };
    // Retry transient database errors with the same fence. A stale/committed
    // epoch is never retried as a new provider submission.
    let mut committed = false;
    for delay_ms in [0, 100, 500, 2000] {
        if delay_ms != 0 {
            tokio::time::sleep(Duration::from_millis(delay_ms)).await;
        }
        match tokio::time::timeout(
            Duration::from_secs(2),
            search.indexnow_release_sender(epoch, sender_minimum, Some(response)),
        )
        .await
        {
            Ok(Ok(true)) => {
                committed = true;
                break;
            }
            Ok(Ok(false)) | Ok(Err(SearchError::Invalid)) => break,
            _ => (),
        }
    }
    if !committed {
        return Err(SearchError::Unavailable);
    }
    report.settled = search.indexnow_finish_batch(&current, retry).await?;
    report.stale += current.len() - report.settled;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn response_backoff_is_bounded_and_pending_key_is_not_success() {
        assert_eq!(retry_seconds(IndexNowResponse::Accepted, 1), None);
        assert_eq!(retry_seconds(IndexNowResponse::KeyPending, 1), Some(900));
        assert_eq!(
            retry_seconds(IndexNowResponse::KeyUnavailable, 1),
            Some(900)
        );
        assert_eq!(
            retry_seconds(IndexNowResponse::Rejected(403), 1),
            Some(86_400)
        );
        let retry = IndexNowResponse::RetryAfter {
            seconds: 120,
            status: Some(429),
        };
        assert_eq!(retry_seconds(retry, 1), Some(120));
        assert_eq!(retry_seconds(retry, 4), Some(480));
        assert_eq!(retry_seconds(retry, i64::MAX), Some(61_440));
        assert_eq!(
            retry_seconds(
                IndexNowResponse::RetryAfter {
                    seconds: u64::MAX,
                    status: Some(503),
                },
                1,
            ),
            Some(86_400)
        );
    }
}
