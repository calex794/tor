//! Exact first-party editor script, enabled only after owner authorization.
use crate::auth_cookies::private_response;
use axum::{
    http::{HeaderValue, StatusCode},
    response::{Html, Response},
};
use base64::{engine::general_purpose::STANDARD, Engine};
use sha2::{Digest, Sha256};

pub(crate) const SCRIPT: &str = include_str!("../../assets/chapter-editor.js");

fn integrity() -> &'static str {
    static HASH: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
        format!("sha256-{}", STANDARD.encode(Sha256::digest(SCRIPT.as_bytes())))
    });
    HASH.as_str()
}

pub(crate) fn matches_query(query: Option<&str>) -> bool {
    query.and_then(|query| query.strip_prefix("chapter-editor=1&v=")) == Some(integrity())
}

pub(super) fn response(mut page: Html<String>, cookies: &[String]) -> Response {
    let Some(end) = page.0.rfind("</body>") else {
        return private_response(StatusCode::INTERNAL_SERVER_ERROR, &[]);
    };
    let hash = integrity();
    page.0.insert_str(
        end,
        &format!(
            r#"<script src="/assets/appearance.js?chapter-editor=1&amp;v={hash}" integrity="{hash}"></script>"#
        ),
    );
    let mut response = private_response(page, cookies);
    if response.status() == StatusCode::OK {
        let policy = format!(
            "default-src 'none'; script-src '{hash}'; style-src 'self'; img-src 'self'; connect-src 'none'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'"
        );
        let Ok(value) = HeaderValue::from_str(&policy) else {
            return private_response(StatusCode::INTERNAL_SERVER_ERROR, &[]);
        };
        response.headers_mut().insert("content-security-policy", value);
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_script_only_on_successful_editor_response() {
        let hash = integrity();
        assert!(matches_query(Some(&format!("chapter-editor=1&v={hash}"))));
        assert!(!matches_query(Some("chapter-editor=1")));
        assert!(!matches_query(Some("chapter-editor=1&v=wrong")));
        let result = response(Html("<html><body></body></html>".to_owned()), &[]);
        let csp = result.headers()["content-security-policy"].to_str().unwrap();
        assert!(csp.contains(&format!("script-src '{hash}';")));
        assert!(csp.contains("connect-src 'none';"));
        assert!(!csp.contains("script-src 'self'"));
        assert_eq!(result.headers()["cache-control"], "no-store");
        let denied = response(Html("invalid page".to_owned()), &[]);
        assert_eq!(denied.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert!(denied.headers()["content-security-policy"]
            .to_str()
            .unwrap()
            .contains("script-src 'none'"));
    }
}
