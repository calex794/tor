//! GLOBAL-UI-01: an ordinary server-owned shell opts into two exact assets.
//! The authentication router owns support endpoints. No body inspection, account
//! lookups, writes, reader/admin policy changes or route admission are added.
use super::{dialog_integrity, pinned_assets, search_integrity};
use axum::{
    extract::Request,
    http::{header, Method, StatusCode},
    middleware::Next,
    response::Response,
    Router,
};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use sha2::{Digest, Sha256};
use std::{cell::Cell, sync::LazyLock};

// Keep the existing aggregate byte contract for callers and ongoing form work.
// The independently served prefix is strictly presentation-only.
const APPEARANCE: &str = include_str!("../../assets/tor-appearance.js");
const PREFERENCES_END: &str = "\n// SEARCH-V2.1.";
const SUPPORT: &[u8] = include_bytes!("../../assets/newboo-support-widget.js");

pub(crate) fn preferences_source() -> &'static str {
    APPEARANCE
        .split_once(PREFERENCES_END)
        .expect("reviewed preferences boundary")
        .0
}

fn preferences_integrity() -> &'static str {
    static INTEGRITY: LazyLock<String> =
        LazyLock::new(|| format!("sha256-{}", STANDARD.encode(Sha256::digest(preferences_source()))));
    INTEGRITY.as_str()
}

fn support_integrity() -> &'static str {
    static INTEGRITY: LazyLock<String> =
        LazyLock::new(|| format!("sha256-{}", STANDARD.encode(Sha256::digest(SUPPORT))));
    INTEGRITY.as_str()
}

tokio::task_local! {
    static ORDINARY_SHELL: Cell<bool>;
}

fn ordinary_navigation(method: &Method, path: &str) -> bool {
    if *method != Method::GET && *method != Method::HEAD {
        return false;
    }
    ![
        "/api",
        "/assets",
        "/covers",
        "/sitemaps",
        "/ops",
        "/odmen",
        "/admin",
        "/moderation",
        "/internal",
        "/reader",
        "/read",
        "/__bp_honeypot",
        "/_fallback",
        "/_tor-fallback",
    ]
    .iter()
    .any(|prefix| {
        path == *prefix
            || path
                .strip_prefix(*prefix)
                .is_some_and(|rest| rest.starts_with('/'))
    })
}

/// Called only on the canonical template, before inserting any page content.
/// Outside the authenticated site router (unit/demo/reader), keep old markup.
pub(crate) fn decorate(html: String) -> String {
    if ORDINARY_SHELL.try_with(|used| used.set(true)).is_err() {
        return html;
    }
    let preferences = preferences_integrity();
    let support = support_integrity();
    let html = html.replacen(
        r#"<script src="/assets/appearance.js"></script>"#,
        &format!(
            r#"<script src="/assets/appearance.js?preferences=1&amp;v={preferences}" integrity="{preferences}"></script><script src="/assets/appearance.js"></script>"#
        ),
        1,
    );
    let html = html.replacen("<body>", "<body data-tor-global-ui>", 1);
    html.replacen(
        "</body>",
        &format!(
            r#"<script src="/assets/support-widget.js?v={support}" integrity="{support}" defer></script></body>"#
        ),
        1,
    )
}

fn allow(response: &mut Response) {
    // The existing navigation middleware may already have pinned the public
    // login dialog and/or search enhancement. No other CSP modes are expanded.
    let dialog = dialog_integrity();
    let search = search_integrity();
    let extra = [preferences_integrity(), support_integrity()];
    for prior in [&[][..], &[dialog][..], &[search][..], &[dialog, search][..]] {
        pinned_assets::allow(response, prior, &extra, true);
    }
}

pub(super) fn instrument(app: Router) -> Router {
    app.layer(axum::middleware::from_fn(with_ui))
}

async fn with_ui(request: Request, next: Next) -> Response {
    if !ordinary_navigation(request.method(), request.uri().path()) {
        return next.run(request).await;
    }
    ORDINARY_SHELL
        .scope(Cell::new(false), async move {
            let mut response = next.run(request).await;
            if ORDINARY_SHELL.with(Cell::get)
                && response.status() == StatusCode::OK
                && response
                    .headers()
                    .get(header::CONTENT_TYPE)
                    .and_then(|value| value.to_str().ok())
                    .is_some_and(|value| value.starts_with("text/html"))
            {
                allow(&mut response);
            }
            response
        })
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::Body, response::Html, routing::get};
    use tower::ServiceExt;

    #[test]
    fn preferences_are_the_exact_bounded_source_without_search_or_form_scripts() {
        let source = preferences_source();
        assert_eq!(APPEARANCE.matches(PREFERENCES_END).count(), 1);
        assert!(source.contains("torAppearance.v1"));
        assert!(source.trim_end().ends_with("})();"));
        for forbidden in ["fetch(", "XMLHttpRequest", "data-access-save", "tor-header-search"] {
            assert!(!source.contains(forbidden), "{forbidden}");
        }
        assert_eq!(
            preferences_integrity(),
            format!("sha256-{}", STANDARD.encode(Sha256::digest(source)))
        );
    }

    async fn private_page() -> Response {
        crate::auth_cookies::private_response(
            crate::pages::layout("Account", "Settings", "<p>Settings</p>"),
            &[],
        )
    }

    #[tokio::test]
    async fn ordinary_shell_gets_exact_assets_but_reader_admin_and_other_html_do_not() {
        let router = instrument(
            Router::new()
                .route("/me", get(private_page))
                .route("/login", get(private_page))
                .route("/reader/1", get(private_page))
                .route("/odmen", get(private_page))
                .route("/other", get(|| async { Html("<p>other</p>") })),
        );
        for (route, enabled) in [
            ("/me", true),
            ("/login", true),
            ("/reader/1", false),
            ("/odmen", false),
            ("/other", false),
        ] {
            let response = router
                .clone()
                .oneshot(
                    axum::http::Request::builder()
                        .uri(route)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            let csp = response
                .headers()
                .get("content-security-policy")
                .map(|value| value.to_str().unwrap().to_owned())
                .unwrap_or_default();
            if enabled {
                assert!(csp.contains(&format!(
                    "script-src '{}' '{}';",
                    preferences_integrity(),
                    support_integrity()
                )));
                assert!(csp.contains("connect-src 'self';"));
                assert!(!csp.contains("script-src 'self'"));
                assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
                assert_eq!(response.headers()["x-frame-options"], "DENY");
            } else {
                assert!(!csp.contains(preferences_integrity()));
                assert!(!csp.contains(support_integrity()));
            }
            let bytes = axum::body::to_bytes(response.into_body(), 128 * 1024)
                .await
                .unwrap();
            let html = String::from_utf8(bytes.to_vec()).unwrap();
            assert_eq!(html.contains("data-tor-global-ui"), enabled, "{route}");
            assert_eq!(html.contains("appearance.js?preferences=1"), enabled);
            assert_eq!(html.contains("support-widget.js?v="), enabled);
            if enabled {
                assert_eq!(html.matches("support-widget.js?v=").count(), 1);
                assert!(html.contains(&format!("integrity=\"{}\"", preferences_integrity())));
                assert!(html.contains(&format!("integrity=\"{}\"", support_integrity())));
            }
        }
    }

    #[test]
    fn previous_public_dialog_and_search_pins_are_preserved() {
        let mut response = crate::auth_cookies::private_response("page", &[]);
        super::super::allow_pinned_dialog(&mut response);
        super::super::allow_pinned_search(&mut response);
        allow(&mut response);
        let csp = response.headers()["content-security-policy"]
            .to_str()
            .unwrap();
        for hash in [
            dialog_integrity(),
            search_integrity(),
            preferences_integrity(),
            support_integrity(),
        ] {
            assert!(csp.contains(hash));
        }
        assert_eq!(csp.matches("connect-src").count(), 1);
    }
}
