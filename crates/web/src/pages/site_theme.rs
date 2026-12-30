//! Request-local site appearance. Only a fixed, non-sensitive enum reaches HTML.
//! The reader uses a separate shell and retains its own display preferences.
use axum::{
    extract::Request,
    http::{header, HeaderMap, HeaderValue},
    middleware::Next,
    response::Response,
    Router,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Theme {
    System,
    Light,
    Dark,
}

impl Theme {
    const fn attribute(self) -> &'static str {
        match self {
            Self::System => " data-tor-theme=\"system\"",
            Self::Light => " data-tor-theme=\"light\"",
            Self::Dark => " data-tor-theme=\"dark\"",
        }
    }
}

tokio::task_local! {
    static SITE_THEME: Option<Theme>;
}

pub(crate) fn cookie_theme(headers: &HeaderMap) -> Option<Theme> {
    for raw in headers.get_all(header::COOKIE) {
        let Ok(raw) = raw.to_str() else {
            continue;
        };
        for pair in raw.split(';') {
            let Some(("tor-ui-theme-v1", mode)) = pair.trim().split_once('=') else {
                continue;
            };
            return match mode {
                "system" => Some(Theme::System),
                "light" => Some(Theme::Light),
                "dark" => Some(Theme::Dark),
                _ => None,
            };
        }
    }
    None
}

pub(crate) fn apply(html: &mut String, theme: Theme) {
    // Match only the root of our server-owned shell, never user content.
    let prefix = "<html lang=\"ru\"";
    let offset = if html.starts_with("<!doctype html>\n") {
        "<!doctype html>\n".len()
    } else {
        0
    };
    let Some(root) = html[offset..].strip_prefix(prefix) else {
        return;
    };
    let Some(end) = root.find('>') else {
        return;
    };
    if !root[..end].contains(" data-tor-theme=") {
        html.insert_str(offset + prefix.len() + end, theme.attribute());
    }
}

pub(super) fn render(mut html: String) -> String {
    if let Ok(Some(theme)) = SITE_THEME.try_with(|theme| *theme) {
        apply(&mut html, theme);
    }
    html
}

// Existing standalone book/library renderers also use the shared allowlist.
// The operation is idempotent when the common shell already set the theme.
pub(crate) fn apply_cookie(html: &mut String, headers: &HeaderMap) {
    if let Some(theme) = cookie_theme(headers) {
        apply(html, theme);
    }
}

pub(crate) fn instrument(app: Router) -> Router {
    app.layer(axum::middleware::from_fn(with_theme))
}

async fn with_theme(request: Request, next: Next) -> Response {
    let theme = cookie_theme(request.headers());
    let mut response = SITE_THEME.scope(theme, next.run(request)).await;
    let headers = response.headers_mut();
    let is_html = headers
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("text/html"));
    // The same HTML URL can render either explicit theme or the OS fallback.
    // Preserve no-store, CSP, existing Vary values and all response bytes.
    if is_html
        && !headers
            .get_all(header::VARY)
            .iter()
            .filter_map(|value| value.to_str().ok())
            .flat_map(|value| value.split(','))
            .any(|value| value.trim() == "*" || value.trim().eq_ignore_ascii_case("cookie"))
    {
        headers.append(header::VARY, HeaderValue::from_static("Cookie"));
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::Body, http::StatusCode, routing::get};
    use tower::ServiceExt;

    #[test]
    fn theme_attributes_are_const_and_exact() {
        const ATTRIBUTES: [&str; 3] = [
            Theme::System.attribute(),
            Theme::Light.attribute(),
            Theme::Dark.attribute(),
        ];
        assert_eq!(
            ATTRIBUTES,
            [
                " data-tor-theme=\"system\"",
                " data-tor-theme=\"light\"",
                " data-tor-theme=\"dark\""
            ]
        );
    }

    #[test]
    fn only_fixed_theme_values_are_rendered_and_existing_attributes_survive() {
        for (cookie, expected) in [
            ("tor-ui-theme-v1=dark", Some("dark")),
            ("tor-ui-theme-v1=light", Some("light")),
            ("tor-ui-theme-v1=system", Some("system")),
            ("tor-ui-theme-v1=dark%22", None),
            ("tor-ui-theme-v1=Dark", None),
            ("session=unchanged", None),
        ] {
            let mut headers = HeaderMap::new();
            headers.insert(header::COOKIE, HeaderValue::from_static(cookie));
            let original = "<!doctype html>\n<html lang=\"ru\" data-tor-style=\"minimal\"><body>Book</body></html>";
            let mut html = original.to_owned();
            apply_cookie(&mut html, &headers);
            apply_cookie(&mut html, &headers);
            if let Some(expected) = expected {
                assert!(html.contains(&format!("data-tor-theme=\"{expected}\"")));
                assert_eq!(html.matches("data-tor-theme=").count(), 1);
                assert!(html.contains("data-tor-style=\"minimal\""));
            } else {
                assert_eq!(html, original);
            }
            assert!(html.ends_with("<body>Book</body></html>"));
        }
    }

    async fn request_theme(app: Router, cookie: &'static str) -> String {
        let request = axum::http::Request::builder()
            .uri("/account")
            .header(header::COOKIE, cookie)
            .body(Body::empty())
            .unwrap();
        let response = app.oneshot(request).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let headers = response.headers();
        assert_eq!(headers[header::CACHE_CONTROL], "no-store");
        assert_eq!(headers[header::VARY], "Cookie");
        assert!(headers["content-security-policy"]
            .to_str()
            .unwrap()
            .contains("script-src 'none'"));
        let bytes = axum::body::to_bytes(response.into_body(), 128 * 1024)
            .await
            .unwrap();
        String::from_utf8(bytes.to_vec()).unwrap()
    }

    #[tokio::test]
    async fn common_shell_is_request_local_and_does_not_relax_private_csp() {
        let app = instrument(Router::new().route(
            "/account",
            get(|| async {
                tokio::task::yield_now().await;
                crate::auth_cookies::private_response(
                    crate::pages::layout("Account", "Settings", "<p>Settings</p>"),
                    &[],
                )
            }),
        ));
        let (dark, light, fallback) = tokio::join!(
            request_theme(app.clone(), "tor-ui-theme-v1=dark"),
            request_theme(app.clone(), "tor-ui-theme-v1=light"),
            request_theme(app, "tor-ui-theme-v1=dark%22"),
        );
        assert!(dark.contains("<html lang=\"ru\" data-tor-theme=\"dark\">"));
        assert!(light.contains("<html lang=\"ru\" data-tor-theme=\"light\">"));
        assert!(fallback.contains("<html lang=\"ru\">"));
        assert!(!fallback.contains("data-tor-theme=\"dark%22\""));
    }
}
