//! Guest excerpt response: no storage grant, full reader or open evidence.
use super::{auth_cookies, free_reader_csp, pages};
use axum::{
    http::{header, HeaderValue},
    response::Response,
};

/// No full reader, open/progress evidence, comment/quote data or provider grant
/// is reachable through this early-return response. Both GET and HEAD use
/// the same private cache and indexing policy.
pub(super) fn guest_excerpt_response(
    excerpt: &tor_reading::services::GuestChapterExcerpt,
    anonymous: bool,
) -> Response {
    let csp = match free_reader_csp(false) {
        Ok(value) => value,
        Err(status) => return auth_cookies::private_response(status, &[]),
    };
    let html = pages::guest_chapter(excerpt);
    let html = if anonymous {
        pages::seo_head::attach_preview(
            html,
            &pages::seo_head::chapter_preview_head(
                excerpt.chapter_id,
                &excerpt.book_title,
                &excerpt.chapter_title,
                false,
            ),
        )
    } else {
        html
    };
    let mut response = auth_cookies::private_response(html, &[]);
    let headers = response.headers_mut();
    headers.insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("private, no-store"),
    );
    headers.insert(header::VARY, HeaderValue::from_static("Cookie"));
    headers.insert(
        "x-robots-tag",
        HeaderValue::from_static("noindex, nofollow"),
    );
    headers.insert("content-security-policy", csp);
    response
}

#[cfg(test)]
mod guest_excerpt_response_tests {
    use super::*;
    use axum::http::StatusCode;
    use tor_reading::services::GuestChapterExcerpt;

    #[test]
    fn guest_excerpt_is_private_noindex_and_has_no_storage_connection() {
        let response = guest_excerpt_response(
            &GuestChapterExcerpt {
                book_id: 1,
                chapter_id: 2,
                version_id: 3,
                policy_revision: 4,
                book_title: "Book".into(),
                chapter_title: "Chapter".into(),
                text: String::new(),
            },
            true,
        );
        assert_eq!(response.status(), StatusCode::OK);
        let headers = response.headers();
        assert_eq!(headers[header::CACHE_CONTROL], "private, no-store");
        assert_eq!(headers[header::VARY], "Cookie");
        assert_eq!(headers["x-robots-tag"], "noindex, nofollow");
        assert!(headers["content-security-policy"]
            .to_str()
            .unwrap()
            .contains("connect-src 'self';"));
        assert!(!headers.contains_key(header::SET_COOKIE));
        assert!(!headers.contains_key(header::ETAG));
    }
}
