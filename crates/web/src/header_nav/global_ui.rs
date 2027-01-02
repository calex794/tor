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

pub(crate) fn preferences_integrity() -> &'static str {
    static INTEGRITY: LazyLock<String> = LazyLock::new(|| {
        format!(
            "sha256-{}",
            STANDARD.encode(Sha256::digest(preferences_source()))
        )
    });
    INTEGRITY.as_str()
}

pub(crate) fn support_integrity() -> &'static str {
    static INTEGRITY: LazyLock<String> =
        LazyLock::new(|| format!("sha256-{}", STANDARD.encode(Sha256::digest(SUPPORT))));
    INTEGRITY.as_str()
}

struct Shell {
    rendered: Cell<bool>,
    legacy: bool,
}

tokio::task_local! {
    static ORDINARY_SHELL: Shell;
}

const LEGACY_TAG: &str = r#"<script src="/assets/appearance.js"></script>"#;

fn ordinary_navigation(request: &Request) -> bool {
    if request.method() != Method::GET && request.method() != Method::HEAD {
        return false;
    }
    let headers = request.headers();
    if headers
        .get("sec-fetch-dest")
        .is_some_and(|value| value != "document")
        || headers
            .get("sec-fetch-mode")
            .is_some_and(|value| value != "navigate")
        || [
            "x-tor-auth-dialog",
            "x-requested-with",
            "hx-request",
            "range",
        ]
        .iter()
        .any(|name| headers.contains_key(*name))
    {
        return false;
    }
    let path = request.uri().path();
    ![
        "/api",
        "/assets",
        "/covers",
        "/sitemaps",
        "/ops",
        "/odmen",
        "/moderation",
        "/internal",
        "/reader",
        "/read",
        "/me/library/saved",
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

// Keep the legacy aggregate for the existing header search and the old
// enhanced form surfaces. This is not a CSP grant: their original policy
// still determines whether the aggregate runs. New ordinary pages need no
// route-specific registration to receive the two global components.
fn legacy_search_route(path: &str) -> bool {
    matches!(path, "/" | "/catalog")
}

fn legacy_form_content(content: &str) -> bool {
    [
        "id=\"author-edit-chapter-form\"",
        "id=\"book-description\"",
        "data-bp-default=",
        "id=\"book-guest-mode\"",
        "data-access-form",
        "data-property-save-form",
        "id=\"new-book-form\"",
        "data-team-book-picker",
    ]
    .iter()
    .any(|marker| content.contains(*marker))
}

/// Called only on the canonical template, before inserting any page content.
/// Outside the authenticated site router (unit/demo/reader), keep old markup.
pub(crate) fn decorate(html: String, content: &str) -> String {
    // Older readers still render through the site template. Do not mount
    // support, read preferences or grant network access in those readers.
    if content.contains(r#"class="section reader-page" data-free-reader"#)
        || content.contains(r#" tor-personal-reader">"#)
    {
        return html;
    }
    let Ok(legacy) = ORDINARY_SHELL.try_with(|shell| {
        shell.rendered.set(true);
        shell.legacy || legacy_form_content(content)
    }) else {
        return html;
    };
    let preferences = preferences_integrity();
    let support = support_integrity();
    let old = if legacy { LEGACY_TAG } else { "" };
    let html = html.replacen(
        LEGACY_TAG,
        &format!(
            r#"<script src="/assets/appearance.js?preferences=1&amp;v={preferences}" integrity="{preferences}"></script>{old}"#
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

/// FLOW appends its own exact asset after the site middleware. Accept only
/// the four known global policies, never an arbitrary hash-bearing directive.
pub(crate) fn matches_pinned_directive(directive: &str) -> bool {
    let dialog = dialog_integrity();
    let search = search_integrity();
    let extra = [preferences_integrity(), support_integrity()];
    for prior in [&[][..], &[dialog][..], &[search][..], &[dialog, search][..]] {
        let hashes: Vec<_> = prior.iter().copied().chain(extra).collect();
        if directive.trim() == pinned_assets::script_directive(&hashes) {
            return true;
        }
    }
    false
}

pub(super) fn instrument(app: Router) -> Router {
    app.layer(axum::middleware::from_fn(with_ui))
}

async fn with_ui(request: Request, next: Next) -> Response {
    if !ordinary_navigation(&request) {
        return next.run(request).await;
    }
    let shell = Shell {
        rendered: Cell::new(false),
        legacy: legacy_search_route(request.uri().path()),
    };
    ORDINARY_SHELL
        .scope(shell, async move {
            let mut response = next.run(request).await;
            if ORDINARY_SHELL.with(|shell| shell.rendered.get())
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
        for forbidden in [
            "fetch(",
            "XMLHttpRequest",
            "data-access-save",
            "tor-header-search",
        ] {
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
                .route("/me/library/saved/1", get(private_page))
                .route("/odmen", get(private_page))
                .route("/other", get(|| async { Html("<p>other</p>") })),
        );
        for (route, enabled) in [
            ("/me", true),
            ("/login", true),
            ("/reader/1", false),
            ("/me/library/saved/1", false),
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
                assert!(!html.contains(LEGACY_TAG), "{route}: unrelated aggregate");
                assert_eq!(html.matches("support-widget.js?v=").count(), 1);
                assert!(html.contains(&format!("integrity=\"{}\"", preferences_integrity())));
                assert!(html.contains(&format!("integrity=\"{}\"", support_integrity())));
            }
        }
    }

    #[tokio::test]
    async fn legacy_features_remain_opt_in_and_fragments_do_not_enable_global_ui() {
        let router = instrument(
            Router::new()
                .route("/", get(private_page))
                .route("/login", get(private_page))
                .route(
                    "/me/books/new",
                    get(|| async {
                        crate::auth_cookies::private_response(
                            crate::pages::layout(
                                "New book",
                                "Native form",
                                r#"<form id="new-book-form"></form>"#,
                            ),
                            &[],
                        )
                    }),
                ),
        );
        for route in ["/", "/me/books/new"] {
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
            let bytes = axum::body::to_bytes(response.into_body(), 128 * 1024)
                .await
                .unwrap();
            let html = String::from_utf8(bytes.to_vec()).unwrap();
            assert!(html.contains(LEGACY_TAG), "{route}");
            assert!(html.contains("appearance.js?preferences=1"), "{route}");
        }
        for (name, value) in [
            ("x-tor-auth-dialog", "1"),
            ("x-requested-with", "fetch"),
            ("hx-request", "true"),
            ("sec-fetch-dest", "empty"),
            ("sec-fetch-mode", "cors"),
            ("range", "bytes=0-10"),
        ] {
            let response = router
                .clone()
                .oneshot(
                    axum::http::Request::builder()
                        .uri("/login")
                        .header(name, value)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            let csp = response.headers()["content-security-policy"]
                .to_str()
                .unwrap();
            assert!(csp.contains("script-src 'none'"));
            let bytes = axum::body::to_bytes(response.into_body(), 128 * 1024)
                .await
                .unwrap();
            let html = String::from_utf8(bytes.to_vec()).unwrap();
            assert!(!html.contains("data-tor-global-ui"), "{name}");
            assert!(!html.contains("support-widget.js?v="), "{name}");
        }
    }

    #[tokio::test]
    async fn legacy_reader_content_never_receives_global_scripts() {
        let app = instrument(Router::new().route(
            "/personal-books/1/chapters/2",
            get(|| async {
                crate::auth_cookies::private_response(
                    crate::pages::layout(
                        "Personal chapter",
                        "Private text",
                        r#"<section class="section tor-public-surface tor-personal tor-personal-reader"><p>Text</p></section>"#,
                    ),
                    &[],
                )
            }),
        ));
        let response = app
            .oneshot(
                axum::http::Request::builder()
                    .uri("/personal-books/1/chapters/2")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        let csp = response.headers()["content-security-policy"]
            .to_str()
            .unwrap();
        assert!(csp.contains("script-src 'none'"));
        assert!(!csp.contains("connect-src"));
        let bytes = axum::body::to_bytes(response.into_body(), 128 * 1024)
            .await
            .unwrap();
        let html = String::from_utf8(bytes.to_vec()).unwrap();
        assert!(!html.contains("data-tor-global-ui"));
        assert!(!html.contains("support-widget.js?v="));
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
