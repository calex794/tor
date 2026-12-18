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
    dialog_only_directive(directive) || script_free_directive(directive)
}

pub(super) async fn script(query: axum::extract::RawQuery) -> Response {
    if query.0.as_deref() == Some("reading=3") {
        return (
            [
                (header::CONTENT_TYPE, "application/javascript"),
                (header::CACHE_CONTROL, "public, max-age=300"),
                (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            ],
            concat!(
                "(() => {\n",
                include_str!("../../assets/flow_reading_core.js"),
                include_str!("../../assets/flow_reading.js"),
                "})();"
            ),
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
    let has_issuer = request
        .extensions()
        .get::<std::sync::Arc<dyn tor_contracts::exposure::ObservationIssuer>>()
        .is_some();
    let is_get = request.method() == Method::GET;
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
    let html_response = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|h| h.to_str().ok())
        .is_some_and(|h| h.starts_with("text/html"));
    // Cache isolation does not depend on successfully buffering or transforming
    // HTML. A renderer may have already issued opaque per-response proofs.
    if has_issuer && html_response {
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
            parts.status = StatusCode::SERVICE_UNAVAILABLE;
            parts.headers.remove(header::CONTENT_LENGTH);
            no_store(&mut parts.headers);
            return Response::from_parts(parts, Body::empty());
        }
    };
    let Ok(original) = std::str::from_utf8(&bytes) else {
        return Response::from_parts(parts, Body::from(bytes));
    };
    // Only the verified reader handler can supply this extension. No
    // grant or session on GET, including pages without any card proofs.
    let mut rendered;
    let original = if let (Some(state), Some(page), Some(head)) = (
        state.as_ref(),
        parts.extensions.remove::<super::ReadingPage>(),
        original.find("</head>"),
    ) && let Some(marker) = super::reading::marker(state, page)
    {
        rendered = original.to_owned();
        rendered.insert_str(head, &marker);
        no_store(&mut parts.headers);
        parts.headers.remove(header::CONTENT_LENGTH);
        if !rendered.contains("data-flow-proof=") {
            return Response::from_parts(parts, Body::from(rendered));
        }
        rendered.as_str()
    } else {
        original
    };
    if !original.contains("data-flow-proof=") {
        return Response::from_parts(parts, Body::from(bytes));
    }
    no_store(&mut parts.headers);
    let Some(at) = original.rfind("</body>") else {
        return Response::from_parts(parts, Body::from(bytes));
    };
    let mut html = original.to_owned();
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
    if let (Some(state), Some(roster), Some(head)) = (state, roster, original.find("</head>")) {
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
    let mut has_connect = false;
    let mut directives = Vec::new();
    for directive in policy.split(';').map(str::trim).filter(|s| !s.is_empty()) {
        let mut tokens = directive.split_ascii_whitespace();
        let name = tokens.next().unwrap_or_default();
        has_connect |= name == "connect-src";
        if dialog_only_directive(directive) {
            directives.push(format!("{directive} '{}'", observation_integrity()));
        } else if script_free_directive(directive) {
            // A proof-bearing page needs this reviewed asset, not general
            // same-origin script access. Preserve the existing strict boundary.
            directives.push(format!("script-src '{}'", observation_integrity()));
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
