//! IndexNow transport. Explicit caller-owned activation; no runtime registration.
use crate::domain::{
    indexnow::{payload, valid_key, IndexNowPath},
    seo_urls::TrustedSeoOrigin,
    SearchError,
};
use std::time::Duration;

const ENDPOINT: &str = "https://api.indexnow.org/indexnow";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IndexNowResponse {
    Accepted,
    KeyPending,
    RetryAfter(u64),
    Rejected(u16),
}

fn classify(status: u16, retry_after: Option<&str>) -> IndexNowResponse {
    match status {
        200 => IndexNowResponse::Accepted,
        202 => IndexNowResponse::KeyPending,
        429 | 500..=599 => IndexNowResponse::RetryAfter(
            retry_after
                .and_then(|value| value.parse::<u64>().ok())
                .unwrap_or(60)
                .clamp(60, 86_400),
        ),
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
            .timeout(Duration::from_secs(15))
            .user_agent("TOR-IndexNow/1")
            .build()
            .map_err(|_| SearchError::Unavailable)?;
        Ok(Self {
            http,
            origin,
            key: key.to_owned(),
        })
    }

    /// The managed dispatcher must recheck the durable claim and live
    /// public/withdrawn decision before invoking this transport.
    pub async fn send(&self, paths: &[IndexNowPath]) -> Result<IndexNowResponse, SearchError> {
        let body = payload(&self.origin, &self.key, paths).ok_or(SearchError::Invalid)?;
        let response = match self.http.post(ENDPOINT).json(&body).send().await {
            Ok(response) => response,
            Err(_) => return Ok(IndexNowResponse::RetryAfter(60)),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn response_statuses_are_not_confused_with_indexing() {
        assert_eq!(classify(200, None), IndexNowResponse::Accepted);
        assert_eq!(classify(202, None), IndexNowResponse::KeyPending);
        assert_eq!(
            classify(429, Some("120")),
            IndexNowResponse::RetryAfter(120)
        );
        assert_eq!(classify(429, Some("0")), IndexNowResponse::RetryAfter(60));
        assert_eq!(
            classify(503, Some("9999999")),
            IndexNowResponse::RetryAfter(86_400)
        );
        for status in [301, 400, 403, 422] {
            assert_eq!(classify(status, None), IndexNowResponse::Rejected(status));
        }
    }
}
