//! A-04/A-06/A-07 HTTP scoping and credential API on disposable PostgreSQL.
use axum::{
    body::{to_bytes, Body},
    extract::ConnectInfo,
    http::{header, Request, StatusCode},
    Router,
};
use std::{
    net::SocketAddr,
    num::NonZeroU32,
    time::{SystemTime, UNIX_EPOCH},
};
use tor_accounts::{
    repositories::PgAccounts,
    services::security::{generate_session_token, hash_password, session_token_digest},
};
use tower::ServiceExt;

const ORIGIN: &str = "http://127.0.0.1:3098";
async fn call(
    app: &Router,
    method: &str,
    path: &str,
    cookies: &str,
    origin: &str,
    body: String,
) -> axum::response::Response {
    let mut req = Request::builder()
        .method(method)
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::COOKIE, cookies)
        .header(header::ORIGIN, origin)
        .body(Body::from(body))
        .unwrap();
    req.extensions_mut()
        .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 41906))));
    app.clone().oneshot(req).await.unwrap()
}
async fn json(response: axum::response::Response) -> serde_json::Value {
    let bytes = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
    serde_json::from_slice(&bytes).unwrap()
}

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL"]
async fn a_04_a_06_profile_http_rejects_guest_foreign_actor_csrf_and_stale_revision() {
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    assert!(url.ends_with("/tor_ci") && url.contains("127.0.0.1"));
    let catalog = tor_books::repositories::PgCatalog::connect(&url)
        .await
        .unwrap();
    let pool = catalog.pool();
    let accounts = PgAccounts::from_pool(pool.clone());
    let app = tor_web::router_with_postgres_reading_auth(
        catalog,
        tor_reading::repositories::PgReader::new(pool.clone()),
        accounts.clone(),
        false,
        ORIGIN.into(),
    );
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let alice = generate_session_token();
    let bob = generate_session_token();
    let hash = hash_password("OriginalSecurePassword2026").unwrap();
    let ttl = NonZeroU32::new(3600).unwrap();
    let alice_id = accounts
        .register_with_session(
            &format!("http-alice-{nonce}@example.invalid"),
            "Alice",
            &hash,
            &session_token_digest(&alice),
            ttl,
        )
        .await
        .unwrap();
    let bob_id = accounts
        .register_with_session(
            &format!("http-bob-{nonce}@example.invalid"),
            "Bob",
            &hash,
            &session_token_digest(&bob),
            ttl,
        )
        .await
        .unwrap();
    assert_eq!(
        call(&app, "GET", "/api/v1/me", "", ORIGIN, String::new())
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );
    let response = call(
        &app,
        "GET",
        "/api/v1/me",
        &format!("tor-dev-session={alice}"),
        ORIGIN,
        String::new(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let csrf_cookie = response
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|h| h.to_str().unwrap())
        .find(|h| h.starts_with("tor-dev-csrf="))
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let p = json(response).await;
    assert_eq!(p["id"], alice_id.to_string());
    assert!(p.get("password_hash").is_none());
    assert!(p.get("email").is_none());
    assert!(p.get("email_normalized").is_none());
    let csrf = p["csrf_token"].as_str().unwrap();
    let cookies = format!("tor-dev-session={alice}; {csrf_cookie}");
    let payload = serde_json::json!({"expected_revision":0,"display_name":"Alice updated","handle":format!("http{alice_id}"),"adult_enabled":true,"csrf_token":csrf});
    assert_eq!(
        call(
            &app,
            "PATCH",
            "/api/v1/me",
            &cookies,
            "https://evil.invalid",
            payload.to_string()
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(
            &app,
            "PATCH",
            "/api/v1/me",
            &format!("tor-dev-session={alice}"),
            ORIGIN,
            payload.to_string()
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    let mut forged = payload.clone();
    forged["user_id"] = serde_json::json!(bob_id.to_string());
    assert_eq!(
        call(
            &app,
            "PATCH",
            "/api/v1/me",
            &cookies,
            ORIGIN,
            forged.to_string()
        )
        .await
        .status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        call(
            &app,
            "PATCH",
            "/api/v1/me",
            &cookies,
            ORIGIN,
            payload.to_string()
        )
        .await
        .status(),
        StatusCode::OK
    );
    assert_eq!(
        call(
            &app,
            "PATCH",
            "/api/v1/me",
            &cookies,
            ORIGIN,
            payload.to_string()
        )
        .await
        .status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        accounts
            .profile(bob_id)
            .await
            .unwrap()
            .unwrap()
            .display_name,
        "Bob"
    );
    for handle in [String::new(), format!("replacement{alice_id}")] {
        let request = serde_json::json!({
            "expected_revision": 1,
            "handle": handle,
            "csrf_token": csrf
        });
        let response = call(
            &app,
            "PATCH",
            "/api/v1/me",
            &cookies,
            ORIGIN,
            request.to_string(),
        )
        .await;
        assert_eq!(response.status(), StatusCode::CONFLICT);
        assert_eq!(json(response).await["error"]["code"], "HANDLE_LOCKED");
    }
    for (old, canonical) in [
        ("/me/notification-settings", "/me/settings?tab=notifications"),
        ("/me/recommendations", "/me/settings?tab=recommendations"),
        ("/me/recommendations?after=17", "/me/settings?tab=exclusions&after=17"),
    ] {
        let response = call(&app, "GET", old, &cookies, ORIGIN, String::new()).await;
        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        assert_eq!(response.headers()[header::LOCATION], canonical);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    }
    for invalid in ["/me/settings?tab=unknown", "/me/settings?tab=security&tab=profile", "/me/recommendations?after=-1"] {
        let response = call(&app, "GET", invalid, &cookies, ORIGIN, String::new()).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    }
    let settings = call(&app, "GET", "/me/settings", &cookies, ORIGIN, String::new()).await;
    assert_eq!(settings.status(), StatusCode::OK);
    let html = to_bytes(settings.into_body(), 64 * 1024).await.unwrap();
    let html = std::str::from_utf8(&html).unwrap();
    assert!(html.contains(&format!("@http{alice_id}")));
    assert!(!html.contains("name=\"handle\""));
    let stable = format!("/users/by-handle/http{alice_id}");
    assert!(html.contains(&format!("href=\"{stable}\"")));
    assert_stable_public_profile(&app, &stable, alice_id, &cookies, csrf).await;
    let change = serde_json::json!({"current_password":"OriginalSecurePassword2026","new_password":"NewSecurePassword2026","csrf_token":csrf});
    let changed = call(
        &app,
        "POST",
        "/api/v1/me/password",
        &cookies,
        ORIGIN,
        change.to_string(),
    )
    .await;
    assert_eq!(changed.status(), StatusCode::NO_CONTENT);
    assert!(accounts
        .active_session_user(&session_token_digest(&alice))
        .await
        .unwrap()
        .is_none());
    assert_eq!(
        accounts
            .active_session_user(&session_token_digest(&bob))
            .await
            .unwrap(),
        Some(bob_id)
    );
    assert_eq!(
        call(&app, "GET", "/api/v1/me", &cookies, ORIGIN, String::new())
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );
}

#[path = "auth_spray_http_pg.rs"]
mod auth_spray;

async fn assert_stable_public_profile(
    app: &Router,
    stable: &str,
    alice_id: i64,
    cookies: &str,
    csrf: &str,
) {
    for path in [
        stable.to_owned(),
        format!("/users/by-handle/HTTP{alice_id}"),
    ] {
        let response = call(app, "GET", &path, "", ORIGIN, String::new()).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        let body = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
        let html = std::str::from_utf8(&body).unwrap();
        assert!(html.contains("<h1>Alice updated</h1>"));
        assert!(html.contains(&format!("@http{alice_id}")));
        assert!(html.contains("noindex"));
        assert!(!html.contains("http-alice-"));
        assert!(!html.contains("password_hash"));
        assert!(!html.contains(">Почта</button>"));
    }
    for path in [
        "/users/by-handle/private%40example.invalid".to_owned(),
        format!("/users/by-handle/missing{alice_id}"),
        "/users/by-handle/ab".to_owned(),
    ] {
        assert_eq!(
            call(app, "GET", &path, "", ORIGIN, String::new())
                .await
                .status(),
            StatusCode::NOT_FOUND
        );
    }

    // Display-name collisions cannot redirect a stable handle to another account.
    let renamed = serde_json::json!({
        "expected_revision": 1,
        "display_name": "Bob",
        "csrf_token": csrf
    });
    let response = call(
        app,
        "PATCH",
        "/api/v1/me",
        cookies,
        ORIGIN,
        renamed.to_string(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let response = call(app, "GET", stable, "", ORIGIN, String::new()).await;
    assert_eq!(response.status(), StatusCode::OK);
    let body = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
    let html = std::str::from_utf8(&body).unwrap();
    assert!(html.contains("<h1>Bob</h1>"));
    assert!(html.contains(&format!("@http{alice_id}")));
    assert_eq!(
        call(app, "GET", "/users/Bob", "", ORIGIN, String::new())
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    let restored = serde_json::json!({
        "expected_revision": 2,
        "display_name": "Alice updated",
        "csrf_token": csrf
    });
    let response = call(
        app,
        "PATCH",
        "/api/v1/me",
        cookies,
        ORIGIN,
        restored.to_string(),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
}
