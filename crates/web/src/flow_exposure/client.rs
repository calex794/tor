use super::{compact_render, Runtime};
use axum::{
    body::{to_bytes, Body, HttpBody},
    extract::{Request, State},
    http::{header, HeaderMap, HeaderValue, Method, StatusCode},
    middleware::Next,
    response::{IntoResponse, Response},
};

use base64::{engine::general_purpose::STANDARD, Engine as _};
use sha2::{Digest, Sha256};

fn observation_integrity() -> &'static str {
    static INTEGRITY: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
        format!(
            "sha256-{}",
            STANDARD.encode(Sha256::digest(include_bytes!(
                "../../assets/flow_observations.js"
            )))
        )
    });
    INTEGRITY.as_str()
}

// Only extend the precise reviewed guest dialog policy, never an arbitrary hash.
fn dialog_only_directive(directive: &str) -> bool {
    let mut tokens = directive.split_ascii_whitespace();
    tokens.next() == Some("script-src")
        && tokens
            .next()
            .is_some_and(|token| token == format!("'{}'", crate::header_nav::dialog_integrity()))
        && tokens.next().is_none()
}

fn script_free_directive(directive: &str) -> bool {
    directive
        .split_ascii_whitespace()
        .eq(["script-src", "'none'"])
}

fn pinned_directive(directive: &str) -> bool {
    dialog_only_directive(directive)
        || script_free_directive(directive)
        || crate::header_nav::global_ui::matches_pinned_directive(directive)
}

const READING_SCRIPT: &str = concat!(
    "(() => {\n",
    include_str!("../../assets/flow_reading_core.js"),
    include_str!("../../assets/flow_reading.js"),
    "})();"
);

pub(super) fn reading_integrity() -> &'static str {
    static HASH: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
        format!("sha256-{}", STANDARD.encode(Sha256::digest(READING_SCRIPT)))
    });
    HASH.as_str()
}

pub(super) async fn script(query: axum::extract::RawQuery) -> Response {
    if query.0.as_deref() == Some("reading=3") {
        return (
            [
                (header::CONTENT_TYPE, "application/javascript"),
                (header::CACHE_CONTROL, "public, max-age=300"),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            ],
            READING_SCRIPT,
        )
            .into_response();
    }
    card_script().await
}

async fn card_script() -> Response {
    (
        [
            (
                header::CONTENT_TYPE,
                "application/javascript; charset=utf-8",
            ),
            (header::CACHE_CONTROL, "public, max-age=300"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        ],
        include_str!("../../assets/flow_observations.js"),
    )
        .into_response()
}
pub(super) async fn append_script(
    State(state): State<Option<Runtime>>,
    mut request: Request,
    next: Next,
) -> Response {
    let compact_only = state.as_ref().is_some_and(|state| state.compact_only);
    let has_issuer = request
        .extensions()
        .get::<std::sync::Arc<dyn tor_contracts::exposure::ObservationIssuer>>()
        .is_some();
    let is_get = request.method() == Method::GET;
    let is_post = request.method() == Method::POST;
    // Axum executes GET handlers for HEAD and then discards HTML. Such requests
    // must not register opportunities for cards that were never delivered.
    if !is_get {
        request
            .extensions_mut()
            .remove::<std::sync::Arc<dyn tor_contracts::exposure::ObservationIssuer>>();
    }
    let roster = state
        .as_ref()
        .and_then(|state| compact_render::begin(state, &mut request));
    let mut response = next.run(request).await;
    // A verified FREE acknowledgement or exact authorized source may
    // carry an opaque offer. The browser starts only after verified render.
    let scoped_delivery = response
        .extensions_mut()
        .remove::<super::ScopedReadingDelivery>()
        .filter(|_| (is_get || is_post) && response.status() == StatusCode::OK)
        .map(|delivery| delivery.0);
    let confirmed = response
        .extensions_mut()
        .remove::<super::ReadingDelivery>()
        .filter(|_| is_post && response.status() == StatusCode::NO_CONTENT)
        .map(|delivery| delivery.0.into());
    if let (Some(state), Some(delivery)) = (state.as_ref(), confirmed.or(scoped_delivery))
        && super::reading::delivery_headers(state, delivery, response.headers_mut())
    {
        no_store(response.headers_mut());
    }
    let html_response = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|h| h.to_str().ok())
        .is_some_and(|h| h.starts_with("text/html"));
    // Cache isolation does not depend on successfully buffering or transforming
    // HTML. A renderer may have already issued opaque per-response proofs.
    if (has_issuer
        || roster.is_some()
        || response.extensions().get::<super::ReadingPage>().is_some()
        || response
            .extensions()
            .get::<super::ScopedReading>()
            .is_some())
        && html_response
    {
        no_store(response.headers_mut());
    }
    if !is_get
        || response.status() != StatusCode::OK
        || !html_response
        || response
            .body()
            .size_hint()
            .exact()
            .is_none_or(|n| n > 2 * 1024 * 1024)
    {
        return response;
    }
    let (mut parts, body) = response.into_parts();
    let bytes = match to_bytes(body, 2 * 1024 * 1024).await {
        Ok(b) => b,
        Err(_) => {
            if let Some(state) = state
                .as_ref()
                .filter(|s| s.compact_only && roster.is_some())
            {
                state.compact_failure();
            }
            parts.status = StatusCode::SERVICE_UNAVAILABLE;
            parts.headers.remove(header::CONTENT_LENGTH);
            no_store(&mut parts.headers);
            return Response::from_parts(parts, Body::empty());
        }
    };
    let Ok(original) = std::str::from_utf8(&bytes) else {
        return Response::from_parts(parts, Body::from(bytes));
    };
    let reading_page = parts
        .extensions
        .remove::<super::ScopedReading>()
        .or_else(|| {
            parts
                .extensions
                .remove::<super::ReadingPage>()
                .map(Into::into)
        });
    let reading_marker = if let (Some(state), Some(page), Some(head)) =
        (state.as_ref(), reading_page, original.find("</head>"))
    {
        super::reading::marker(state, page).map(|marker| (head, marker))
    } else {
        None
    };
    let has_cards = original.contains("data-flow-proof=");
    if !has_cards && reading_marker.is_none() {
        return Response::from_parts(parts, Body::from(bytes));
    }
    no_store(&mut parts.headers);
    let mut html = original.to_owned();
    if let Some((head, marker)) = reading_marker {
        html.insert_str(head, &marker);
        if !has_cards
            && let Some(policy) = parts
                .headers
                .get("content-security-policy")
                .and_then(|h| h.to_str().ok())
                .filter(|policy| policy.split(';').any(script_free_directive))
            && let Ok(value) = HeaderValue::from_str(&asset_policy(policy, reading_integrity()))
        {
            parts.headers.insert("content-security-policy", value);
        }
    }
    if !has_cards {
        parts.headers.remove(header::CONTENT_LENGTH);
        return Response::from_parts(parts, Body::from(html));
    }
    if compact_only {
        let marker = if let (Some(state), Some(roster), Some(_), Some(_)) = (
            state.as_ref(),
            roster.as_ref(),
            original.find("</head>"),
            original.rfind("</body>"),
        ) {
            compact_render::signed_marker(state, roster, original).await
        } else {
            None
        };
        if let Some(marker) = marker {
            let head = html.find("</head>").expect("checked above");
            html.insert_str(head, &marker);
            html = compact_render::standalone_markers(&html, true);
        } else {
            if let Some(state) = state.as_ref() {
                state.compact_failure();
            }
            html = compact_render::standalone_markers(&html, false);
            parts.headers.remove(header::CONTENT_LENGTH);
            return Response::from_parts(parts, Body::from(html));
        }
    }
    let Some(at) = html.rfind("</body>") else {
        return Response::from_parts(parts, Body::from(bytes));
    };
    let pinned = parts
        .headers
        .get("content-security-policy")
        .and_then(|h| h.to_str().ok())
        .is_some_and(|policy| policy.split(';').any(pinned_directive));
    if pinned {
        let integrity = observation_integrity();
        html.insert_str(
            at,
            &format!("<script defer src=\"/assets/flow-observations.js?v={integrity}\" integrity=\"{integrity}\"></script>"),
        );
    } else if compact_only {
        // Old cached JS does not understand standalone ordinals.
        let integrity = observation_integrity();
        html.insert_str(
            at,
            &format!("<script defer src=\"/assets/flow-observations.js?v={integrity}\"></script>"),
        );
    } else {
        html.insert_str(
            at,
            "<script defer src=\"/assets/flow-observations.js\"></script>",
        );
    }
    if let Some(policy) = parts
        .headers
        .get("content-security-policy")
        .and_then(|h| h.to_str().ok())
    {
        let updated = observation_policy(policy);
        if let Ok(value) = HeaderValue::from_str(&updated) {
            parts.headers.insert("content-security-policy", value);
        }
    }
    if !compact_only
        && let (Some(state), Some(roster), Some(head)) = (state, roster, original.find("</head>"))
    {
        let marker = compact_render::signed_marker(&state, &roster, original).await;
        if let Some(marker) = marker {
            html.insert_str(head, &marker);
            html = compact_render::index_markers(&html);
        }
    }
    parts.headers.remove(header::CONTENT_LENGTH);
    Response::from_parts(parts, Body::from(html))
}

fn no_store(headers: &mut HeaderMap) {
    headers.remove(header::ETAG);
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
}

fn observation_policy(policy: &str) -> String {
    asset_policy(policy, observation_integrity())
}

fn asset_policy(policy: &str, integrity: &str) -> String {
    let mut has_connect = false;
    let mut directives = Vec::new();
    for directive in policy.split(';').map(str::trim).filter(|s| !s.is_empty()) {
        let mut tokens = directive.split_ascii_whitespace();
        let name = tokens.next().unwrap_or_default();
        has_connect |= name == "connect-src";
        if dialog_only_directive(directive)
            || crate::header_nav::global_ui::matches_pinned_directive(directive)
        {
            directives.push(format!("{directive} '{integrity}'"));
        } else if script_free_directive(directive) {
            // A proof-bearing page needs this reviewed asset, not general
            // same-origin script access. Preserve the existing strict boundary.
            directives.push(format!("script-src '{integrity}'"));
        } else if name == "connect-src"
            && tokens.next() == Some("'none'")
            && tokens.next().is_none()
        {
            directives.push(format!("{name} 'self'"));
        } else {
            directives.push(directive.to_owned());
        }
    }
    if !has_connect {
        directives.push("connect-src 'self'".into());
    }
    // Explicit separators also cover an existing CSP without a trailing ';'.
    format!("{};", directives.join("; "))
}

#[cfg(test)]
mod tests;
