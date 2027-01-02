//! Same-origin immutable dictionary and engine. Never accepts chapter data.
use axum::{
    http::{header, HeaderValue},
    response::{IntoResponse, Response},
};
use base64::{engine::general_purpose::STANDARD, Engine};
use sha2::{Digest, Sha256};

const ENGINE: &str = concat!(
    "/*\n",
    include_str!("../../../assets/vendor/spellcheck/nspell.LICENSE"),
    "\n",
    include_str!("../../../assets/vendor/spellcheck/is-buffer.LICENSE"),
    "\n",
    include_str!("../../../assets/vendor/spellcheck/ru/license"),
    "\n*/\n",
    include_str!("../../../assets/vendor/spellcheck/loader.js"),
    "\n",
    include_str!("../../../assets/vendor/spellcheck/modules-1.js"),
    "\n",
    include_str!("../../../assets/vendor/spellcheck/modules-2.js"),
    "\n",
    include_str!("../../../assets/vendor/spellcheck/modules-3.js"),
    "\n",
    include_str!("../../../assets/vendor/spellcheck/modules-4.js"),
    "\n",
    include_str!("../../../assets/vendor/spellcheck/modules-5.js"),
    "\n",
    include_str!("../../../assets/chapter-spellcheck-core.js"),
    "\n",
);

fn script() -> &'static str {
    static SCRIPT: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
        let aff = serde_json::to_string(include_str!(
            "../../../assets/vendor/spellcheck/ru/index.aff"
        ))
        .expect("static affix string");
        let dic = serde_json::to_string(include_str!(
            "../../../assets/vendor/spellcheck/ru/index.dic"
        ))
        .expect("static dictionary string");
        format!("{ENGINE}startRussianSpellcheckWorker(self, {aff}, {dic});\n")
    });
    SCRIPT.as_str()
}

pub(super) fn version() -> &'static str {
    static HASH: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
        format!(
            "sha256-{}",
            STANDARD.encode(Sha256::digest(script().as_bytes()))
        )
    });
    HASH.as_str()
}

pub(crate) fn matches_query(query: Option<&str>) -> bool {
    query.and_then(|query| query.strip_prefix("chapter-spellcheck=1&v=")) == Some(version())
}

pub(crate) fn response() -> Response {
    let mut response = (
        [
            (
                header::CONTENT_TYPE,
                "application/javascript; charset=utf-8",
            ),
            (header::CACHE_CONTROL, "public, max-age=31536000, immutable"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        script(),
    )
        .into_response();
    response.headers_mut().insert(
        "content-security-policy",
        HeaderValue::from_static(
            "default-src 'none'; script-src 'none'; connect-src 'none'; worker-src 'none'",
        ),
    );
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_worker_version_and_no_connections() {
        assert!(matches_query(Some(&format!(
            "chapter-spellcheck=1&v={}",
            version()
        ))));
        assert!(!matches_query(Some("chapter-spellcheck=1&v=wrong")));
        let headers = response();
        assert_eq!(
            headers.headers()["content-security-policy"],
            "default-src 'none'; script-src 'none'; connect-src 'none'; worker-src 'none'"
        );
        assert!(script().contains("startRussianSpellcheckWorker(self,"));
        assert!(script().contains("146269"));
    }
}
