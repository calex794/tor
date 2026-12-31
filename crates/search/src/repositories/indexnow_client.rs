//! Fixed-provider IndexNow transport with exact HTTPS ownership preflight.
use crate::domain::{
    indexnow::{key_location, payload, valid_key, IndexNowPath},
    seo_urls::TrustedSeoOrigin,
    SearchError,
};
use crate::services::indexnow::IndexNowTransport;
use async_trait::async_trait;
use std::time::{Duration, SystemTime};

pub use crate::domain::indexnow::IndexNowResponse;

const ENDPOINT: &str = "https://api.indexnow.org/indexnow";

fn retry_after_seconds(value: Option<&str>, now: SystemTime) -> u64 {
    value
        .and_then(|value| {
            value.parse::<u64>().ok().or_else(|| {
                let deadline = httpdate::parse_http_date(value).ok()?;
                let remaining = deadline.duration_since(now).unwrap_or_default();
                Some(
                    remaining
                        .as_secs()
                        .saturating_add(u64::from(remaining.subsec_nanos() != 0)),
                )
            })
        })
        .unwrap_or(60)
        .clamp(60, 86_400)
}

fn classify(status: u16, retry_after: Option<&str>) -> IndexNowResponse {
    match status {
        200 => IndexNowResponse::Accepted,
        202 => IndexNowResponse::KeyPending,
        429 | 500..=599 => IndexNowResponse::RetryAfter {
            seconds: retry_after_seconds(retry_after, SystemTime::now()),
            status: Some(status),
        },
        code => IndexNowResponse::Rejected(code),
    }
}

/// No redirect, request URL configuration, provider body logging or raw
/// response persistence. A successful response is not proof of indexing.
pub struct IndexNowClient {
    http: reqwest::Client,
    origin: TrustedSeoOrigin,
    key: String,
}

impl IndexNowClient {
    pub fn new(origin: TrustedSeoOrigin, key: &str) -> Result<Self, SearchError> {
        if !valid_key(key) {
            return Err(SearchError::Invalid);
        }
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(3))
            .timeout(Duration::from_secs(10))
            .user_agent("TOR-IndexNow/1")
            .build()
            .map_err(|_| SearchError::Unavailable)?;
        Ok(Self {
            http,
            origin,
            key: key.to_owned(),
        })
    }

    /// Before each nonempty batch, verify the exact key through actual HTTPS
    /// ingress. No redirects, cookies, unbounded body or provider POST on failure.
    async fn key_verified(&self) -> bool {
        let Some(location) = key_location(&self.origin, &self.key) else {
            return false;
        };
        let check = async {
            let Ok(mut response) = self.http.get(location).send().await else {
                return false;
            };
            let plain_text = response
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .is_some_and(|value| {
                    value
                        .split(';')
                        .next()
                        .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("text/plain"))
                });
            if response.status() != reqwest::StatusCode::OK
                || !plain_text
                || response.content_length().is_some_and(|len| len > 128)
            {
                return false;
            }
            let mut body = Vec::with_capacity(128);
            loop {
                match response.chunk().await {
                    Ok(Some(chunk)) if body.len().saturating_add(chunk.len()) <= 128 => {
                        body.extend_from_slice(&chunk);
                    }
                    Ok(None) => return body.as_slice() == self.key.as_bytes(),
                    _ => return false,
                }
            }
        };
        tokio::time::timeout(Duration::from_secs(4), check)
            .await
            .unwrap_or(false)
    }

    /// The managed dispatcher must recheck the durable claim and live
    /// public/withdrawn decision before invoking this transport.
    pub async fn send(&self, paths: &[IndexNowPath]) -> Result<IndexNowResponse, SearchError> {
        let body = payload(&self.origin, &self.key, paths).ok_or(SearchError::Invalid)?;
        if !self.key_verified().await {
            return Ok(IndexNowResponse::KeyUnavailable);
        }
        let response = match self.http.post(ENDPOINT).json(&body).send().await {
            Ok(response) => response,
            Err(_) => {
                return Ok(IndexNowResponse::RetryAfter {
                    seconds: 60,
                    status: None,
                });
            }
        };
        Ok(classify(
            response.status().as_u16(),
            response
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok()),
        ))
    }
}

#[async_trait]
impl IndexNowTransport for IndexNowClient {
    async fn submit(&self, paths: &[IndexNowPath]) -> Result<IndexNowResponse, SearchError> {
        self.send(paths).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn response_statuses_are_not_confused_with_indexing() {
        assert_eq!(classify(200, None), IndexNowResponse::Accepted);
        assert_eq!(classify(202, None), IndexNowResponse::KeyPending);
        assert_eq!(
            classify(429, Some("120")),
            IndexNowResponse::RetryAfter {
                seconds: 120,
                status: Some(429),
            }
        );
        assert_eq!(retry_after_seconds(Some("0"), SystemTime::now()), 60);
        assert_eq!(
            classify(503, Some("9999999")),
            IndexNowResponse::RetryAfter {
                seconds: 86_400,
                status: Some(503),
            }
        );
        let now = SystemTime::UNIX_EPOCH;
        let date = httpdate::fmt_http_date(now + Duration::from_secs(180));
        assert_eq!(retry_after_seconds(Some(&date), now), 180);
        for status in [301, 400, 403, 422] {
            assert_eq!(classify(status, None), IndexNowResponse::Rejected(status));
        }
    }
}
