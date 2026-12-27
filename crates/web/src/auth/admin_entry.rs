//! Private administrative entry point. This is a URL alias, NOT an ACL.
mod sessions;
mod users;
use super::*;
use axum::{http::HeaderValue, response::Html};

/// Keep the feature-specific storage registration out of the shared auth router.
#[cfg(feature = "s3-free")]
pub(super) fn storage_routes() -> Router<AuthState> {
    super::admin_s3::router()
}

#[cfg(not(feature = "s3-free"))]
pub(super) fn storage_routes() -> Router<AuthState> {
    Router::new()
}

pub(super) fn routes() -> Router<AuthState> {
    storage_routes()
        .merge(sessions::router())
        .merge(users::router())
}

fn body(counts: pages::admin_shell::AttentionCounts) -> Html<String> {
    pages::layout(
        "Администрирование",
        "Доступ к административным разделам TOR.",
        &pages::admin_shell::landing(counts),
    )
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
    let (covers, registrations, deletions) = tokio::join!(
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
        )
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
    let mut response = private_response(body(counts), &[]);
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
        let html = body(pages::admin_shell::AttentionCounts::default()).0;
        assert!(html.contains("Администрирование TOR"));
        assert!(html.contains(r#"class="admin-shell admin-shell--landing""#));
        assert!(html.contains(r#"href="/odmen/audience""#));
        assert!(html.contains(r#"href="/odmen/support""#));
        assert!(html.contains(r#"href="/me""#));
        assert_eq!(
            html.contains(r#"href="/odmen/storage/s3""#),
            cfg!(feature = "s3-free")
        );
        assert!(!html.contains("csrf_token"));
        assert!(html.contains(r#"href="/odmen/security/traffic""#));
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
