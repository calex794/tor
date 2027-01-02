//! Direct FREE grant request classification; use the existing live HTTP policy.
use crate::auth_cookies::CookiePolicy;
use axum::http::{header, HeaderMap, Method};

/// No capability (and no provider HEAD) for speculative navigation or
/// a HEAD/Range probe of the direct JSON grant endpoint.
pub(super) fn direct_allowed(method: &Method, headers: &HeaderMap, cookies: &CookiePolicy) -> bool {
    *method == Method::GET
        && cookies.same_origin(headers)
        && !headers.contains_key(header::RANGE)
        && !headers.contains_key(header::IF_RANGE)
        && !crate::public_reader_http::is_speculative_navigation(headers)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn direct_grant_rejects_non_reading_and_cross_site_probes() {
        let cookies = CookiePolicy {
            secure: true,
            origin: "https://tor.example.invalid".to_owned(),
        };
        let empty = HeaderMap::new();
        assert!(direct_allowed(&Method::GET, &empty, &cookies));
        assert!(!direct_allowed(&Method::HEAD, &empty, &cookies));
        for (name, value) in [
            ("sec-purpose", "prefetch"),
            ("purpose", "prerender"),
            ("sec-fetch-site", "cross-site"),
            ("origin", "https://other.example.invalid"),
            ("range", "bytes=0-9"),
            ("if-range", "etag"),
        ] {
            let mut headers = HeaderMap::new();
            headers.insert(name, value.parse().unwrap());
            assert!(!direct_allowed(&Method::GET, &headers, &cookies));
        }
    }
}
