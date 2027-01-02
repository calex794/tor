//! Fixed-provider IndexNow transport with exact HTTPS ownership preflight.
use crate::domain::{
    indexnow::{key_location, payload, valid_key, IndexNowPath},
    seo_urls::TrustedSeoOrigin,
    SearchError,
};
use crate::services::indexnow::{IndexNowTransport, SubmissionPermit};
use async_trait::async_trait;
use std::time::{Duration, SystemTime};

pub use crate::domain::indexnow::IndexNowResponse;

const ENDPOINT: &str = "https://api.indexnow.org/indexnow";

fn retry_after_seconds(value: Option<&str>, now: SystemTime) -> u64 {
    value
        .map(str::trim)
        .and_then(|value| {
            if !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit()) {
                // An overflowing decimal still represents a large restriction.
                return Some(value.parse::<u64>().unwrap_or(u64::MAX));
            }
            let deadline = httpdate::parse_http_date(value).ok()?;
            let remaining = deadline.duration_since(now).unwrap_or_default();
            Some(
                remaining
                    .as_secs()
                    .saturating_add(u64::from(remaining.subsec_nanos() != 0)),
            )
        })
        .unwrap_or(60)
        .max(60)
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
    #[cfg(test)]
    fixture: Option<String>,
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
            #[cfg(test)]
            fixture: None,
        })
    }

    /// Before each nonempty batch, verify the exact key through actual HTTPS
    /// ingress. No redirects, cookies, unbounded body or provider POST on failure.
    async fn key_verified(&self) -> bool {
        let Some(location) = key_location(&self.origin, &self.key) else {
            return false;
        };
        #[cfg(test)]
        let location = match &self.fixture {
            Some(base) => format!("{base}/{}.txt", self.key),
            None => location,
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
        if paths.is_empty() || paths.len() > crate::domain::indexnow::MAX_BATCH {
            return Err(SearchError::Invalid);
        }
        if !self.key_verified().await {
            return Ok(IndexNowResponse::KeyUnavailable);
        }
        self.post(paths).await
    }

    async fn post(&self, paths: &[IndexNowPath]) -> Result<IndexNowResponse, SearchError> {
        let body = payload(&self.origin, &self.key, paths).ok_or(SearchError::Invalid)?;
        #[cfg(test)]
        let endpoint = self.fixture.as_ref().map(|base| format!("{base}/indexnow"));
        #[cfg(test)]
        let endpoint = endpoint.as_deref().unwrap_or(ENDPOINT);
        #[cfg(not(test))]
        let endpoint = ENDPOINT;
        let response = match self.http.post(endpoint).json(&body).send().await {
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
    async fn preflight(&self) -> bool {
        self.key_verified().await
    }

    async fn submit(&self, paths: &[IndexNowPath]) -> Result<IndexNowResponse, SearchError> {
        self.send(paths).await
    }

    async fn submit_preflighted(
        &self,
        paths: &[IndexNowPath],
        _permit: SubmissionPermit,
    ) -> Result<IndexNowResponse, SearchError> {
        self.post(paths).await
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
                seconds: 9_999_999,
                status: Some(503),
            }
        );
        assert_eq!(
            classify(429, Some("172800")),
            IndexNowResponse::RetryAfter {
                seconds: 172_800,
                status: Some(429),
            }
        );
        assert_eq!(
            retry_after_seconds(Some("184467440737095516160"), SystemTime::now()),
            u64::MAX
        );
        assert_eq!(retry_after_seconds(Some("invalid"), SystemTime::now()), 60);
        let now = SystemTime::UNIX_EPOCH;
        let date = httpdate::fmt_http_date(now + Duration::from_secs(180));
        assert_eq!(retry_after_seconds(Some(&date), now), 180);
        let date = httpdate::fmt_http_date(now + Duration::from_secs(172_800));
        assert_eq!(retry_after_seconds(Some(&date), now), 172_800);
        for status in [301, 400, 403, 422] {
            assert_eq!(classify(status, None), IndexNowResponse::Rejected(status));
        }
    }
}

#[cfg(test)]
mod transport_tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;

    const KEY: &str = "1234567890abcdef1234567890abcdef";

    #[tokio::test]
    async fn exact_ingress_proof_precedes_every_post() {
        for (code, proof, expected) in [
            (200, KEY, IndexNowResponse::KeyPending),
            (200, "wrong", IndexNowResponse::KeyUnavailable),
            (302, KEY, IndexNowResponse::KeyUnavailable),
        ] {
            let socket = TcpListener::bind("127.0.0.1:0").unwrap();
            let origin = TrustedSeoOrigin::from_config("https://pandaolate.ru").unwrap();
            let mut client = IndexNowClient::new(origin, KEY).unwrap();
            client.http = reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .timeout(Duration::from_secs(3))
                .build()
                .unwrap();
            client.fixture = Some(format!("http://{}", socket.local_addr().unwrap()));
            let server = std::thread::spawn(move || {
                let mut requests = Vec::new();
                for step in 0..=usize::from(expected == IndexNowResponse::KeyPending) {
                    let (mut stream, _) = socket.accept().unwrap();
                    stream
                        .set_read_timeout(Some(Duration::from_secs(3)))
                        .unwrap();
                    let mut reader = BufReader::new(&stream);
                    let mut line = String::new();
                    reader.read_line(&mut line).unwrap();
                    requests.push(line.clone());
                    let mut len = 0;
                    loop {
                        line.clear();
                        assert!(reader.read_line(&mut line).unwrap() > 0);
                        if line == "\r\n" {
                            break;
                        }
                        if let Some(size) =
                            line.to_ascii_lowercase().strip_prefix("content-length:")
                        {
                            len = size.trim().parse::<usize>().unwrap();
                        }
                    }
                    if step == 0 {
                        write!(stream, "HTTP/1.1 {code} Proof\r\nConnection: close\r\nContent-Type: text/plain\r\nContent-Length: {}\r\n\r\n{proof}", proof.len()).unwrap();
                    } else {
                        let mut bytes = vec![0; len];
                        reader.read_exact(&mut bytes).unwrap();
                        let body: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
                        assert_eq!(body["urlList"][0], "https://pandaolate.ru/books/1");
                        stream
                            .write_all(b"HTTP/1.1 202 Pending\r\nContent-Length: 0\r\n\r\n")
                            .unwrap();
                    }
                }
                requests
            });
            let path = IndexNowPath::parse("/books/1").unwrap();
            assert_eq!(client.send(&[path]).await.unwrap(), expected);
            let requests = server.join().unwrap();
            assert_eq!(requests[0], format!("GET /{KEY}.txt HTTP/1.1\r\n"));
            if expected == IndexNowResponse::KeyPending {
                assert_eq!(requests[1], "POST /indexnow HTTP/1.1\r\n");
            }
        }
    }
}
