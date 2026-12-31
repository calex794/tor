//! Exact root ownership proof, never a generic file server.
use super::{runtime_policy::SeoRuntimePolicy, trusted_origin};
use crate::AppState;
use axum::{
    extract::State,
    http::{header, HeaderName, HeaderValue, StatusCode, Uri},
    response::{IntoResponse, Response},
};
use tor_search::domain::seo_urls::TrustedSeoOrigin;

fn valid_runtime_key(key: &str) -> bool {
    key.len() == 32
        && key
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        && key.bytes().any(|b| b != b'0')
}

pub(super) fn configured_key() -> Option<(TrustedSeoOrigin, String)> {
    if std::env::var("TOR_INDEXNOW_ENABLED").as_deref() != Ok("1")
        || !SeoRuntimePolicy::from_environment(false).is_ok_and(|policy| policy.books)
    {
        return None;
    }
    let key = std::env::var("TOR_INDEXNOW_KEY").ok()?;
    valid_runtime_key(&key).then_some((trusted_origin()?, key))
}

fn proof(uri: &Uri, key: Option<&str>) -> Response {
    let Some(key) = key.filter(|key| valid_runtime_key(key)) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let expected = format!("/{key}.txt");
    if uri.path_and_query().map(|value| value.as_str()) != Some(expected.as_str()) {
        return StatusCode::NOT_FOUND.into_response();
    }
    (
        [
            (
                header::CONTENT_TYPE,
                HeaderValue::from_static("text/plain; charset=utf-8"),
            ),
            (header::CACHE_CONTROL, HeaderValue::from_static("no-store")),
            (
                HeaderName::from_static("x-robots-tag"),
                HeaderValue::from_static("noindex, nofollow"),
            ),
        ],
        key.to_owned(),
    )
        .into_response()
}

pub(crate) async fn serve(State(state): State<AppState>, uri: Uri) -> Response {
    if state.search.is_none() || state.postgres.is_none() {
        return StatusCode::NOT_FOUND.into_response();
    }
    let configured = configured_key();
    proof(&uri, configured.as_ref().map(|(_, key)| key.as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;

    #[tokio::test]
    async fn only_exact_operator_key_path_is_served() {
        let key = "1234567890abcdef1234567890abcdef";
        let target = format!("/{key}.txt");
        let uri = target.parse().unwrap();
        assert_eq!(proof(&uri, None).status(), StatusCode::NOT_FOUND);
        let response = proof(&uri, Some(key));
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(response.headers()["x-robots-tag"], "noindex, nofollow");
        assert_eq!(
            to_bytes(response.into_body(), 128).await.unwrap().as_ref(),
            key.as_bytes()
        );
        for path in [
            format!("{target}?q=1"),
            format!("{target}/"),
            target.to_uppercase(),
            "/robots.txt".to_owned(),
            "/other.txt".to_owned(),
            "/%31".to_owned(),
            "/".to_owned(),
        ] {
            assert_eq!(
                proof(&path.parse().unwrap(), Some(key)).status(),
                StatusCode::NOT_FOUND
            );
        }
        assert!(!valid_runtime_key("00000000000000000000000000000000"));
        assert!(!valid_runtime_key("fixture-key"));
    }
}
