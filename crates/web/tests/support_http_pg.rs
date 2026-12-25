//! S050/S051: real cookies, guest claim, live admin-role revocation and no leaks.
use axum::{
    body::{to_bytes, Body},
    http::{header, Request, StatusCode},
    response::Response,
    Router,
};
use std::{
    num::NonZeroU32,
    time::{SystemTime, UNIX_EPOCH},
};
use tor_accounts::{
    repositories::PgAccounts,
    services::security::{generate_session_token, hash_password, session_token_digest},
};
use tor_books::repositories::PgCatalog;
use tor_reading::repositories::PgReader;
use tower::ServiceExt;

const ORIGIN: &str = "http://127.0.0.1:3098";
async fn call(
    app: &Router,
    method: &str,
    path: &str,
    cookie: &str,
    body: &str,
    origin: &str,
) -> Response {
    app.clone()
        .oneshot(
            Request::builder()
                .method(method)
                .uri(path)
                .header(header::COOKIE, cookie)
                .header(header::ORIGIN, origin)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(Body::from(body.to_owned()))
                .unwrap(),
        )
        .await
        .unwrap()
}
async fn json_call(app: &Router, cookie: &str, csrf: &str, key: &str, body: &str) -> Response {
    app.clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/support/tickets")
                .header(header::COOKIE, cookie)
                .header(header::ORIGIN, ORIGIN)
                .header(header::CONTENT_TYPE, "application/json")
                .header("x-csrf-token", csrf)
                .header("idempotency-key", key)
                .body(Body::from(body.to_owned()))
                .unwrap(),
        )
        .await
        .unwrap()
}
async fn text(r: Response) -> String {
    String::from_utf8(to_bytes(r.into_body(), 128 * 1024).await.unwrap().to_vec()).unwrap()
}
fn issued(r: &Response) -> String {
    r.headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .map(|c| c.to_str().unwrap().split(';').next().unwrap().to_owned())
        .collect::<Vec<_>>()
        .join("; ")
}
async fn pg(url: &str, sql: String) -> String {
    assert!(url.ends_with("/tor_ci"));
    let url = url.to_owned();
    tokio::task::spawn_blocking(move || {
        let r = std::process::Command::new("psql")
            .args([
                "-X",
                "-A",
                "-t",
                "-q",
                "-v",
                "ON_ERROR_STOP=1",
                "--dbname",
                &url,
                "--command",
                &sql,
            ])
            .output()
            .unwrap();
        assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
        String::from_utf8(r.stdout).unwrap().trim().to_owned()
    })
    .await
    .unwrap()
}

#[tokio::test]
#[ignore = "isolated TEST_DATABASE_URL ending /tor_ci"]
async fn e_11_http_guest_claim_and_live_admin_boundaries() {
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    assert!(url.ends_with("/tor_ci"));
    let catalog = PgCatalog::connect(&url).await.unwrap();
    let pool = catalog.pool().clone();
    let accounts = PgAccounts::from_pool(pool.clone());
    let hash = hash_password("SupportOnlyPassword2026").unwrap();
    let n = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let mut users = Vec::new();
    let mut sessions = Vec::new();
    let mut tokens = Vec::new();
    for i in 0..3 {
        let session = generate_session_token();
        let csrf = generate_session_token();
        users.push(
            accounts
                .register_with_session(
                    &format!("support-http-{n}-{i}@example.invalid"),
                    "Support fixture",
                    &hash,
                    &session_token_digest(&session),
                    NonZeroU32::new(3600).unwrap(),
                )
                .await
                .unwrap(),
        );
        sessions.push(format!("tor-dev-session={session}; tor-dev-csrf={csrf}"));
        tokens.push(csrf);
    }
    pg(
        &url,
        format!(
            "INSERT INTO account_roles(user_id,role,is_active) VALUES({},'author',true)",
            users[0]
        ),
    )
    .await;
    let app = tor_web::router_with_postgres_reading_auth(
        catalog,
        PgReader::new(pool.clone()),
        accounts,
        false,
        ORIGIN.into(),
    );
    let widget = call(&app, "GET", "/support/widget", "", "", ORIGIN).await;
    assert_eq!(widget.status(), StatusCode::OK);
    assert_eq!(widget.headers()[header::CACHE_CONTROL], "no-store");
    let guest = issued(&widget);
    let payload: serde_json::Value = serde_json::from_str(&text(widget).await).unwrap();
    let csrf = payload["csrf_token"].as_str().unwrap();
    assert!(payload["conversation_id"].is_null());
    let capability = guest
        .split("; ")
        .find_map(|c| c.strip_prefix("tor-dev-support="))
        .unwrap();
    let guest_hash = session_token_digest(&format!("tor-support:{capability}"));
    for path in [
        "/support",
        "/support/widget",
        "/support/messages?after_id=0",
        "/api/v1/support/tickets",
    ] {
        assert_eq!(
            call(&app, "GET", path, &guest, "", ORIGIN).await.status(),
            StatusCode::OK
        );
    }
    for body in [
        "",
        "%20%20%20",
        "short",
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    ] {
        let invalid = format!("csrf_token={csrf}&body={body}");
        assert_eq!(
            call(&app, "POST", "/support/messages", &guest, &invalid, ORIGIN)
                .await
                .status(),
            StatusCode::BAD_REQUEST
        );
    }
    assert_eq!(
        json_call(
            &app, &guest, csrf, &"Q".repeat(43), r#"{"message":"short"}"#,
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
    let empty: i64 = sqlx::query_scalar("SELECT count(*) FROM support_conversations WHERE guest_identity_hash=$1")
        .bind(guest_hash.as_slice()).fetch_one(&pool).await.unwrap();
    assert_eq!(empty, 0, "GET and rejected sends must not create support tickets");
    let form = format!("csrf_token={csrf}&body=PRIVATE%20%3Cscript%3E%20Detailed%20description%20of%20the%20problem%20for%20support%20testing&client_message_id=one");
    assert_eq!(
        call(
            &app,
            "POST",
            "/support/messages",
            &guest,
            &form,
            "https://evil.invalid"
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(
            &app,
            "POST",
            "/support/messages",
            &guest,
            "csrf_token=wrong&body=oops",
            ORIGIN
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(
            &app,
            "POST",
            "/support/messages",
            &guest,
            &format!("{form}&requester_user_id={}", users[1]),
            ORIGIN
        )
        .await
        .status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
    for _ in 0..2 {
        assert_eq!(
            call(&app, "POST", "/support/messages", &guest, &form, ORIGIN)
                .await
                .status(),
            StatusCode::SEE_OTHER
        );
    }
    let persisted = call(&app, "GET", "/support/widget", &guest, "", ORIGIN).await;
    let persisted: serde_json::Value = serde_json::from_str(&text(persisted).await).unwrap();
    let chat = persisted["conversation_id"]
        .as_str()
        .unwrap()
        .parse::<i64>()
        .unwrap();
    let page = text(call(&app, "GET", "/support", &guest, "", ORIGIN).await).await;
    assert!(page.contains("PRIVATE &lt;script&gt;"));
    assert!(!page.contains("PRIVATE <script>"));
    let outsider = text(call(&app, "GET", "/support/widget", "", "", ORIGIN).await).await;
    assert!(!outsider.contains("PRIVATE"));
    assert_eq!(
        call(&app, "GET", "/odmen/support", "", "", ORIGIN)
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        call(&app, "GET", "/odmen/support", &sessions[0], "", ORIGIN)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    pg(
        &url,
        format!(
            "INSERT INTO account_roles(user_id,role,is_active) VALUES({},'administrator',true)",
            users[2]
        ),
    )
    .await;
    let list = text(call(&app, "GET", "/odmen/support", &sessions[2], "", ORIGIN).await).await;
    assert!(list.contains("PRIVATE &lt;script&gt;"));
    let path = format!("/odmen/support/{chat}");
    let detail = text(call(&app, "GET", &path, &sessions[2], "", ORIGIN).await).await;
    assert!(detail.contains("PRIVATE &lt;script&gt;"));
    assert!(detail.contains("Статус: открыто."));
    let close_path = format!("{path}/close");
    let reopen_path = format!("{path}/reopen");
    let close_form = format!("csrf_token={}&expected_revision=0", tokens[2]);
    assert_eq!(
        call(&app, "GET", &close_path, &sessions[2], "", ORIGIN)
            .await
            .status(),
        StatusCode::METHOD_NOT_ALLOWED
    );
    assert_eq!(
        call(&app, "POST", &close_path, &sessions[0], &close_form, ORIGIN)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(
            &app,
            "POST",
            &close_path,
            &sessions[2],
            &close_form,
            "https://evil.invalid"
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(
            &app,
            "POST",
            &close_path,
            &sessions[2],
            "csrf_token=invalid&expected_revision=0",
            ORIGIN
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(&app, "POST", &close_path, &sessions[2], &close_form, ORIGIN)
            .await
            .status(),
        StatusCode::SEE_OTHER
    );
    // Repeating a close is harmless; GET remains read-only.
    assert_eq!(
        call(&app, "POST", &close_path, &sessions[2], &close_form, ORIGIN)
            .await
            .status(),
        StatusCode::SEE_OTHER
    );
    let closed_html = text(call(&app, "GET", &path, &sessions[2], "", ORIGIN).await).await;
    assert!(closed_html.contains("Статус: закрыто."));
    assert!(closed_html.contains(&reopen_path));
    assert!(!closed_html.contains("data-admin-support-form"));
    assert_eq!(
        call(
            &app,
            "POST",
            &format!("{path}/messages"),
            &sessions[2],
            &format!(
                "csrf_token={}&body=FORBIDDEN%20CLOSED&client_message_id=closed",
                tokens[2]
            ),
            ORIGIN
        )
        .await
        .status(),
        StatusCode::CONFLICT
    );
    let reopen_form = format!("csrf_token={}&expected_revision=1", tokens[2]);
    assert_eq!(
        call(
            &app,
            "POST",
            &reopen_path,
            &sessions[2],
            &reopen_form,
            ORIGIN
        )
        .await
        .status(),
        StatusCode::SEE_OTHER
    );
    assert_eq!(
        call(&app, "POST", &close_path, &sessions[2], &close_form, ORIGIN)
            .await
            .status(),
        StatusCode::CONFLICT,
        "stale close cannot hide a newer open"
    );
    let open_html = text(call(&app, "GET", &path, &sessions[2], "", ORIGIN).await).await;
    assert!(open_html.contains("Статус: открыто."));
    let audit_count = pg(&url, format!(
        "SELECT count(*) FROM admin_action_audit WHERE actor_id={} AND resource_id={} AND action IN ('support.close','support.reopen')",
        users[2], chat
    )).await;
    assert_eq!(audit_count, "2");
    let reply = format!(
        "csrf_token={}&body=ADMIN%20ANSWER&client_message_id=one",
        tokens[2]
    );
    assert_eq!(
        call(
            &app,
            "POST",
            &format!("{path}/messages"),
            &sessions[0],
            &reply,
            ORIGIN
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(
            &app,
            "POST",
            &format!("{path}/messages"),
            &sessions[2],
            &reply,
            "https://evil.invalid"
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(
            &app,
            "POST",
            &format!("{path}/messages"),
            &sessions[2],
            &reply,
            ORIGIN
        )
        .await
        .status(),
        StatusCode::SEE_OTHER
    );
    assert!(text(
        call(
            &app,
            "GET",
            "/support/messages?after_id=0",
            &guest,
            "",
            ORIGIN
        )
        .await
    )
    .await
    .contains("ADMIN ANSWER"));
    // Preserve existing user history while claiming the same guest transcript.
    let prior = format!(
        "csrf_token={}&body=EXISTING%20HISTORY%20Detailed%20description%20of%20the%20problem%20for%20support%20testing&client_message_id=one",
        tokens[0]
    );
    assert_eq!(
        call(
            &app,
            "POST",
            "/support/messages",
            &sessions[0],
            &prior,
            ORIGIN
        )
        .await
        .status(),
        StatusCode::SEE_OTHER
    );
    let capability = guest
        .split("; ")
        .find(|c| c.starts_with("tor-dev-support="))
        .unwrap();
    let claimed_cookie = format!("{}; {capability}", sessions[0]);
    let claim = call(&app, "GET", "/support/widget", &claimed_cookie, "", ORIGIN).await;
    assert!(claim
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .any(|c| c.to_str().unwrap().contains("tor-dev-support=;")));
    let claimed = text(claim).await;
    assert!(claimed.contains("EXISTING HISTORY"));
    assert!(claimed.contains("PRIVATE"));
    assert!(claimed.contains("ADMIN ANSWER"));
    assert_eq!(
        call(
            &app,
            "GET",
            "/support/widget",
            &format!("{}; {capability}", sessions[1]),
            "",
            ORIGIN
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(&app, "GET", "/support/widget", &guest, "", ORIGIN)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert!(
        text(call(&app, "GET", "/support/widget", &sessions[0], "", ORIGIN).await)
            .await
            .contains("PRIVATE")
    );
    let key = "K".repeat(43);
    let first = json_call(
        &app,
        &sessions[0],
        &tokens[0],
        &key,
        r#"{"message":"JSON support: a detailed description of the problem for support testing."}"#,
    )
    .await;
    assert_eq!(first.status(), StatusCode::OK);
    let first: serde_json::Value = serde_json::from_str(&text(first).await).unwrap();
    let again = json_call(
        &app,
        &sessions[0],
        &tokens[0],
        &key,
        r#"{"message":"JSON support: a detailed description of the problem for support testing."}"#,
    )
    .await;
    let again: serde_json::Value = serde_json::from_str(&text(again).await).unwrap();
    assert_eq!(
        first["message"]["message_id"],
        again["message"]["message_id"]
    );
    assert_eq!(
        json_call(
            &app,
            &sessions[0],
            &tokens[0],
            &key,
            r#"{"message":"different: another detailed description of the problem for support testing."}"#
        )
        .await
        .status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        json_call(&app, &sessions[0], "wrong", &key, r#"{"message":"test"}"#)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        json_call(&app, &sessions[0], &tokens[0], "", r#"{"message":"test"}"#)
            .await
            .status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        json_call(
            &app,
            &sessions[0],
            &tokens[0],
            &key,
            r#"{"message":"test","user_id":"1"}"#
        )
        .await
        .status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
    // Revocation denies both fresh polls and existing editor forms immediately.
    pg(
        &url,
        format!(
            "UPDATE account_roles SET is_active=false WHERE user_id={} AND role='administrator'",
            users[2]
        ),
    )
    .await;
    for endpoint in [&path, &format!("{path}/messages")] {
        assert_eq!(
            call(&app, "GET", endpoint, &sessions[2], "", ORIGIN)
                .await
                .status(),
            StatusCode::FORBIDDEN
        );
    }
    assert_eq!(
        call(
            &app,
            "POST",
            &format!("{path}/messages"),
            &sessions[2],
            &reply,
            ORIGIN
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    for endpoint in [&close_path, &reopen_path] {
        assert_eq!(
            call(
                &app,
                "POST",
                endpoint,
                &sessions[2],
                &format!("csrf_token={}&expected_revision=2", tokens[2]),
                ORIGIN
            )
            .await
            .status(),
            StatusCode::FORBIDDEN,
            "revoked administrator cannot change support state"
        );
    }
    // Disposable tor_ci is dropped after the suite. Deleting referenced users
    // here would violate account_roles/support foreign keys.
}
