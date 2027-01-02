//! Private administrative entry point. This is a URL alias, NOT an ACL.
mod sessions;
mod users;
use super::*;
use axum::{http::HeaderValue, response::Html};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use sha2::{Digest, Sha256};

const BUILD_AGE_SCRIPT: &str = include_str!("../../assets/admin-build-age.js");

/// Keep the feature-specific storage registration out of the shared auth router.
#[cfg(feature = "s3-free")]
pub(super) fn storage_routes() -> Router<AuthState> {
    super::admin_s3::router()
}

#[cfg(not(feature = "s3-free"))]
pub(super) fn storage_routes() -> Router<AuthState> {
    Router::new()
}

pub(super) fn finance_return(
    raw: &str,
    expected_buyer: Option<i64>,
) -> Result<String, StatusCode> {
    users::registry::parse_finance_return(raw, expected_buyer)
}

pub(super) fn routes() -> Router<AuthState> {
    storage_routes()
        .merge(sessions::router())
        .merge(users::router())
}

fn body(counts: pages::admin_shell::AttentionCounts, security: Option<&str>) -> Html<String> {
    body_with_support(counts, security, None)
}

fn body_with_support(
    counts: pages::admin_shell::AttentionCounts,
    security: Option<&str>,
    support: Option<i64>,
) -> Html<String> {
    let mut content = match (security, support) {
        (Some(security), Some(count)) => {
            pages::admin_shell::landing_with_security_and_support(counts, security, Some(count))
        }
        (None, Some(count)) => pages::admin_shell::landing_with_security_and_support(
            counts,
            "<p>Нет доступной сводки безопасности VPS.</p>",
            Some(count),
        ),
        (Some(security), None) => pages::admin_shell::landing_with_security(counts, security),
        (None, None) => pages::admin_shell::landing(counts),
    };
    content.push_str("<script>");
    content.push_str(BUILD_AGE_SCRIPT);
    content.push_str("</script>");
    pages::layout(
        "Администрирование",
        "Доступ к административным разделам TOR.",
        &content,
    )
}

// Only the authorized dashboard may execute this exact, compiled script.
// Keep every other directive from the standard private response unchanged.
fn allow_build_age_script(response: &mut Response) {
    let hash = STANDARD.encode(Sha256::digest(BUILD_AGE_SCRIPT.as_bytes()));
    let policy = response
        .headers()
        .get("content-security-policy")
        .and_then(|value| value.to_str().ok())
        .filter(|value| value.matches("script-src 'none'").count() == 1)
        .and_then(|value| {
            HeaderValue::from_str(
                &value.replace("script-src 'none'", &format!("script-src 'sha256-{hash}'")),
            )
            .ok()
        });
    if let Some(policy) = policy {
        response
            .headers_mut()
            .insert("content-security-policy", policy);
    }
}

/// An unknown visitor and a logged-in non-admin get identical 404 responses.
/// Every /odmen subroute retains its own authorization gate; the URL is not one.
pub(super) async fn page(State(state): State<AuthState>, headers: HeaderMap) -> Response {
    let Some(session) = state.cookies.session_token(&headers) else {
        return deny(StatusCode::NOT_FOUND);
    };
    let digest = session_token_digest(&session);
    let verified = match state.accounts.session_actor(&digest).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return deny(StatusCode::NOT_FOUND),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    if !verified.administrator {
        return deny(StatusCode::NOT_FOUND);
    }
    // Reuse the private moderation counters with live reviewer eligibility.
    // Each optional read is independently bounded; an unavailable source
    // is not an empty queue.
    let covers =
        tor_books::repositories::cover_review::PgCoverReview::new(state.accounts.pool().clone());
    let budget = std::time::Duration::from_millis(250);
    let support =
        tor_support::repositories::postgres::PgSupport::new(state.accounts.pool().clone());
    let (covers, registrations, deletions, security, support) = tokio::join!(
        tokio::time::timeout(budget, covers.pending_count(&digest)),
        tokio::time::timeout(
            budget,
            state
                .accounts
                .moderation_registration_pending_count(&digest)
        ),
        tokio::time::timeout(
            budget,
            state.accounts.moderation_pending_deletion_count(&digest)
        ),
        tokio::time::timeout(budget, super::admin_traffic::overview()),
        tokio::time::timeout(budget, support.admin_attention(&digest))
    );
    let counts = pages::admin_shell::AttentionCounts {
        covers: covers.ok().and_then(Result::ok),
        registrations: registrations.ok().and_then(Result::ok),
        deletions: deletions.ok().and_then(Result::ok),
    };
    // Revalidate after the optional data read; a revoked role cannot receive
    // either the navigation or a queue count.
    match state.accounts.session_actor(&digest).await {
        Ok(Some(actor)) if actor.administrator => {}
        Ok(_) => return deny(StatusCode::NOT_FOUND),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    }
    let security = security.ok();
    let support = support.ok().and_then(Result::ok);
    let html = if support.is_some() {
        body_with_support(counts, security.as_deref(), support)
    } else {
        body(counts, security.as_deref())
    };
    let mut response = private_response(html, &[]);
    allow_build_age_script(&mut response);
    response.headers_mut().insert(
        "x-robots-tag",
        HeaderValue::from_static("noindex, nofollow"),
    );
    response
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::Body, routing::get, Router};
    use tower::ServiceExt;

    #[test]
    fn landing_contains_only_known_server_side_tools() {
        let html = body(pages::admin_shell::AttentionCounts::default(), None).0;
        assert!(!html.contains("<h1>Администрирование TOR</h1>"));
        assert!(html.contains(r#"class="admin-shell admin-shell--landing""#));
        assert!(html.contains(r#"href="/odmen/audience""#));
        assert!(html.contains(r#"href="/odmen/support?state=waiting""#));
        assert!(html.contains(r#"href="/me""#));
        assert_eq!(
            html.contains(r#"href="/odmen/storage/s3""#),
            cfg!(feature = "s3-free")
        );
        assert!(!html.contains("csrf_token"));
        assert!(html.contains(r#"href="/odmen/security/traffic""#));
    }

    #[test]
    fn only_dashboard_authorizes_the_exact_build_age_script() {
        let counts = pages::admin_shell::AttentionCounts::default();
        let mut response = private_response(body(counts, None), &[]);
        allow_build_age_script(&mut response);
        let ordinary = private_response(StatusCode::OK, &[]);
        let hash = STANDARD.encode(Sha256::digest(BUILD_AGE_SCRIPT.as_bytes()));
        let policy = response.headers()["content-security-policy"]
            .to_str()
            .unwrap();
        let original = ordinary.headers()["content-security-policy"]
            .to_str()
            .unwrap();
        assert_eq!(
            policy,
            original.replace("script-src 'none'", &format!("script-src 'sha256-{hash}'"))
        );
        assert_eq!(response.headers()["cache-control"], "no-store");
        assert_eq!(response.headers()["x-frame-options"], "DENY");
        assert!(body(pages::admin_shell::AttentionCounts::default(), None)
            .0
            .contains(&format!("<script>{BUILD_AGE_SCRIPT}</script>")));
        assert!(
            deny(StatusCode::NOT_FOUND).headers()["content-security-policy"]
                .to_str()
                .unwrap()
                .contains("script-src 'none'")
        );
    }

    #[tokio::test]
    async fn ascii_admin_alias_is_routable() {
        // ASCII aliases survive proxy routing without percent-encoding.
        let router = Router::new().route("/odmen", get(|| async { StatusCode::NO_CONTENT }));
        let response = router
            .oneshot(
                axum::http::Request::builder()
                    .uri("/odmen")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::NO_CONTENT);
    }
}
