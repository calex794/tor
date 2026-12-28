//! FND-07: verify the exact signed SINGLE reader's cross-origin HTTP contract.
//! No cookies, redirects, printed capabilities, arbitrary provider endpoint,
//! or browser automation on an external host.
use reqwest::{
    header::{HeaderMap, HeaderValue, ACCESS_CONTROL_ALLOW_ORIGIN, ORIGIN},
    StatusCode, Url,
};
use std::time::Duration;

pub(super) fn canonical_https_origin(raw: &str) -> bool {
    raw.is_ascii()
        && Url::parse(raw).is_ok_and(|url| {
            url.scheme() == "https"
                && url.host_str().is_some()
                && url.origin().ascii_serialization() == raw
        })
}

fn cors_mode(headers: &HeaderMap, origin: &str) -> Option<&'static str> {
    let mut values = headers.get_all(ACCESS_CONTROL_ALLOW_ORIGIN).iter();
    let value = values.next()?.to_str().ok()?;
    if values.next().is_some() {
        return None;
    }
    // newboo-free-s3-reader.js uses mode=cors and credentials=omit.
    // Wildcard is browser-compatible here, not evidence of restrictive IAM.
    if value == origin {
        Some("exact_origin")
    } else if value == "*" {
        Some("wildcard")
    } else {
        None
    }
}

// Invoked by the existing real isolated CI fixture before any network I/O.
// These pure controls do not certify Yandex or change MinIO policy.
pub(super) fn check_cors_contract() {
    const SITE: &str = "https://reader.example.invalid";
    assert!(canonical_https_origin(SITE));
    assert!(canonical_https_origin(
        "https://reader.example.invalid:8443"
    ));
    for bad in [
        "",
        "null",
        "http://reader.example.invalid",
        "https://reader.example.invalid/",
        "https://reader.example.invalid/path",
        "https://reader.example.invalid?x=1",
        "https://reader.example.invalid#x",
        "https://user@reader.example.invalid",
        "https://reader.example.invalid:443",
    ] {
        assert!(!canonical_https_origin(bad));
    }
    let mut headers = HeaderMap::new();
    assert_eq!(cors_mode(&headers, SITE), None);
    for bad in [
        "null",
        "https://other.example.invalid",
        "https://reader.example.invalid, *",
    ] {
        headers.insert(ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static(bad));
        assert_eq!(cors_mode(&headers, SITE), None);
    }
    headers.insert(ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static(SITE));
    assert_eq!(cors_mode(&headers, SITE), Some("exact_origin"));
    headers.append(ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static(SITE));
    assert_eq!(cors_mode(&headers, SITE), None);
    headers.insert(ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    assert_eq!(cors_mode(&headers, SITE), Some("wildcard"));
}

pub(super) async fn verify_reader_download(
    endpoint: &str,
    bucket: &str,
    key: &str,
    grant: &str,
    body: &str,
    reader_origin: Option<&str>,
) -> Option<&'static str> {
    let object = Url::parse(&format!("{endpoint}/{bucket}/{key}")).expect("valid object URL");
    let signed = Url::parse(grant).expect("valid signed object URL");
    let mut unsigned = signed.clone();
    unsigned.set_query(None);
    assert!(
        unsigned == object
            && signed
                .query_pairs()
                .any(|(name, _)| name == "X-Amz-Signature"),
        "grant must target the exact object on the configured provider"
    );
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();
    let mut request = client.get(signed);
    if let Some(origin) = reader_origin {
        assert!(canonical_https_origin(origin));
        request = request.header(ORIGIN, origin);
    }
    let mut response = request
        .send()
        .await
        .map_err(reqwest::Error::without_url)
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let cors = reader_origin.map(|origin| {
        cors_mode(response.headers(), origin).expect("signed reader CORS response refused")
    });
    let mut bytes = Vec::with_capacity(body.len());
    loop {
        let next = response
            .chunk()
            .await
            .map_err(reqwest::Error::without_url)
            .unwrap();
        let Some(chunk) = next else {
            break;
        };
        assert!(
            bytes.len() + chunk.len() <= body.len(),
            "reader returned unexpected bytes"
        );
        bytes.extend_from_slice(&chunk);
    }
    assert_eq!(bytes, body.as_bytes());
    let anonymous = client
        .get(object.clone())
        .send()
        .await
        .map_err(reqwest::Error::without_url)
        .unwrap();
    assert_eq!(
        anonymous.status(),
        StatusCode::FORBIDDEN,
        "storage must deny an unsigned read"
    );
    if let Some(origin) = reader_origin {
        let anonymous = client
            .get(object)
            .header(ORIGIN, origin)
            .send()
            .await
            .map_err(reqwest::Error::without_url)
            .unwrap();
        assert_eq!(
            anonymous.status(),
            StatusCode::FORBIDDEN,
            "CORS origin alone must not grant an unsigned read"
        );
    }
    cors
}
