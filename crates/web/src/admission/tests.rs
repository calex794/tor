use super::*;
use axum::routing::{get, post};
use tower::ServiceExt;

fn app(gate: &Gate, mode: Mode) -> Router {
    let router = Router::new()
        .route("/reader/{id}", get(|| async { StatusCode::OK }))
        .route("/healthz", get(|| async { StatusCode::OK }))
        .route("/logout", post(|| async { StatusCode::SEE_OTHER }))
        .route(
            "/read/paid/{chapter_id}",
            get(|| async { StatusCode::UNAUTHORIZED }),
        );
    gate.attach(router, mode, true)
}

async fn send(app: &Router, path: &str, cookie: &str) -> Response {
    let request = Request::builder()
        .uri(path)
        .header(header::COOKIE, cookie)
        .header("x-real-ip", "192.0.2.1")
        .header("x-forwarded-for", "192.0.2.1")
        .header("user-agent", "Googlebot")
        .body(Body::empty())
        .unwrap();
    app.clone().oneshot(request).await.unwrap()
}

#[tokio::test]
async fn saturation_preserves_confirmed_readers_without_bypassing_live_access_checks() {
    let gate = Gate::default();
    let token = "s".repeat(43);
    let digest = session_token_digest(&token);
    let cookie = format!("__Host-tor-session={token}");
    gate.0.verified(digest, Some(99), None);
    let held: Vec<_> = (0..12)
        .map(|_| gate.0.enter(Work::Browse, None, None).1.unwrap())
        .collect();
    let protected = app(&gate, Mode::Enforce);
    for forged in [
        String::new(),
        format!("tor-dev-session={token}"),
        format!("{cookie}; {cookie}"),
        format!("__Host-tor-session={}", "x".repeat(43)),
    ] {
        let denial = send(&protected, "/reader/1", &forged).await;
        assert_eq!(denial.status(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(denial.headers()[header::RETRY_AFTER], "1");
        assert_eq!(denial.headers()[header::CACHE_CONTROL], "no-store");
    }
    let paid = send(&protected, "/read/paid/1", &cookie).await;
    assert_eq!(paid.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(send(&protected, "/reader/1", &cookie).await.status(), 200);
    assert_eq!(send(&protected, "/healthz", "").await.status(), 200);
    assert_eq!(send(&protected, "/other", "").await.status(), 404);
    for mode in [Mode::Off, Mode::Observe] {
        assert_eq!(send(&app(&gate, mode), "/reader/1", "").await.status(), 200);
    }
    let mut metrics = String::new();
    append_metrics(&mut metrics);
    assert!(metrics.contains("would_limit_capacity"));
    assert!(!metrics.contains(&token));
    assert!(!metrics.contains("192.0.2."));
    drop(held);
    assert_eq!(send(&protected, "/reader/1", "").await.status(), 200);
}

#[tokio::test]
async fn one_account_hits_429_before_capacity_and_invalidation_removes_priority() {
    let gate = Gate::default();
    let token = "a".repeat(43);
    let digest = session_token_digest(&token);
    let cookie = format!("__Host-tor-session={token}");
    gate.0.verified(digest, Some(99), None);
    let held: Vec<_> = (0..4)
        .map(|_| gate.0.enter(Work::Read, Some(&digest), None).1.unwrap())
        .collect();
    let router = app(&gate, Mode::Enforce);
    let denial = send(&router, "/reader/1", &cookie).await;
    assert_eq!(denial.status(), StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(denial.headers()[header::RETRY_AFTER], "1");
    gate.0.scope(None, async { verified(digest, None) }).await;
    assert_eq!(send(&router, "/reader/1", &cookie).await.status(), 200);
    drop(held);
}

#[test]
fn explicit_configuration_and_only_reviewed_methods() {
    assert_eq!(Mode::parse("observe"), Ok(Mode::Observe));
    assert_eq!(Mode::parse("enforce"), Ok(Mode::Enforce));
    assert_eq!(Mode::parse("off"), Ok(Mode::Off));
    assert!(Mode::parse("true").is_err());
    assert!(matches!(classify(&Method::POST, "/catalog"), Route::Bypass));
    assert!(matches!(classify(&Method::POST, "/logout"), Route::Session));
    assert!(matches!(
        classify(&Method::GET, "/sitemap.xml"),
        Route::Bypass
    ));
    assert!(matches!(
        classify(
            &Method::POST,
            "/api/v1/reader/chapters/{chapter_id}/delivery-grants"
        ),
        Route::Protected(Work::Read)
    ));
}
