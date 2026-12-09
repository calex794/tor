//! AB-02: exercise real HTTP preflight with a PostgreSQL-triggered spray lock.
#[path = "support/isolated_test_env.rs"]
mod isolated_env;
use axum::{
    body::{to_bytes, Body},
    extract::ConnectInfo,
    http::{header, Request, StatusCode},
    response::Response,
    Router,
};
use std::{
    net::SocketAddr,
    time::{SystemTime, UNIX_EPOCH},
};
use tor_accounts::{
    repositories::PgAccounts,
    services::{
        auth_observation::AuthObservationSigner, profile::ProfileUpdate, security::hash_password,
    },
};
use tor_books::repositories::PgCatalog;
use tor_reading::repositories::PgReader;
use tower::ServiceExt;

const ORIGIN: &str = "http://127.0.0.1:3098";
const PEER: [u8; 4] = [198, 51, 100, 94];

fn request(method: &str, path: &str, form: &str, cookie: &str, origin: &str) -> Request<Body> {
    let mut req = Request::builder()
        .method(method)
        .uri(path)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(header::COOKIE, cookie)
        .header(header::ORIGIN, origin)
        .body(Body::from(form.to_owned()))
        .unwrap();
    req.extensions_mut()
        .insert(ConnectInfo(SocketAddr::from((PEER, 40002))));
    req
}
async fn send(app: &Router, req: Request<Body>) -> Response {
    app.clone().oneshot(req).await.unwrap()
}
async fn text(reply: Response) -> String {
    let body = to_bytes(reply.into_body(), 128 * 1024).await.unwrap();
    String::from_utf8(body.to_vec()).unwrap()
}
fn login_form(email: &str, csrf: &str) -> String {
    let encoded = email.replace('@', "%40");
    format!("email={encoded}&password=StrongPasswordForAB02%21&csrf_token={csrf}")
}

const PHASE: &str = "TOR_TEST_AUTH_SPRAY_PHASE";
const NONCE: &str = "TOR_TEST_AUTH_SPRAY_NONCE";

fn test_name() -> String {
    let name = "a09_http_spray_guard_responds_without_account_enumeration_or_session";
    match module_path!().split_once("::") {
        Some((_, module)) => format!("{module}::{name}"),
        None => name.to_owned(),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable PostgreSQL tor_ci; no production"]
async fn a09_http_spray_guard_responds_without_account_enumeration_or_session() {
    let test = test_name();
    let fixture_key = "a9".repeat(32);
    if !isolated_env::is_child(&test) {
        isolated_env::run_in_child_with_env(
            &test,
            &[
                ("TOR_AUTH_SPRAY_MODE", Some("enforce")),
                ("TOR_AUTH_SPRAY_KEY", Some(fixture_key.as_str())),
                (PHASE, None),
                (NONCE, None),
            ],
        );
        return;
    }
    let url = std::env::var("TEST_DATABASE_URL").expect("test-only database");
    assert!(url.contains("127.0.0.1") && url.ends_with("/tor_ci"));
    let phase = std::env::var(PHASE).unwrap_or_else(|_| "initial".to_owned());
    let expected_mode = match phase.as_str() {
        "initial" | "fence" => "enforce",
        "off" => "off",
        "observe" => "observe",
        _ => panic!("unknown fixture phase"),
    };
    assert_eq!(
        std::env::var("TOR_AUTH_SPRAY_MODE").as_deref(),
        Ok(expected_mode)
    );
    assert_eq!(
        std::env::var("TOR_AUTH_SPRAY_KEY").as_deref(),
        Ok(fixture_key.as_str())
    );
    let catalog = PgCatalog::connect(&url).await.unwrap();
    let pool = catalog.pool().clone();
    let accounts = PgAccounts::from_pool(pool.clone());
    let reader = PgReader::new(pool.clone());
    let app = tor_web::router_with_postgres_reading_auth(
        catalog,
        reader,
        accounts.clone(),
        false,
        ORIGIN.to_owned(),
    );
    let nonce = if phase == "initial" {
        assert!(std::env::var_os(NONCE).is_none());
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    } else {
        std::env::var(NONCE).unwrap().parse::<u128>().unwrap()
    };
    let known = format!("spray-known-{nonce}@example.invalid");
    let unknown = format!("spray-unknown-{nonce}@example.invalid");
    let handle = format!("spray_{nonce:x}");
    let missing_handle = format!("missing_{nonce:x}");
    let signer = AuthObservationSigner::from_hex(&fixture_key).unwrap();
    if phase == "initial" {
        let hash = hash_password("StrongPasswordForAB02!").unwrap();
        let actor = accounts
            .insert_user(&known, "Spray Reader", &hash)
            .await
            .unwrap();
        let mut claim = ProfileUpdate {
            display_name: None,
            handle: Some(handle.clone()),
            adult_enabled: None,
            expected_revision: 0,
        };
        claim.validate().unwrap();
        assert_eq!(accounts.update_profile(actor, &claim).await.unwrap(), 1);
        let (ip, net) = signer.source(SocketAddr::from((PEER, 40002)).ip());
        for i in 0..20 {
            let victim = signer.target(&format!("spray-target-{nonce}-{}@example.invalid", i % 12));
            accounts
                .record_spray_failure(&ip, &net, &victim, true)
                .await
                .unwrap();
        }
        assert!(accounts.spray_retry_after(&ip).await.unwrap().is_some());
    }

    // CSRF is issued by each real router; all account and source budgets
    // are persisted in the same disposable PostgreSQL database.
    let login_page = send(&app, request("GET", "/login", "", "", ORIGIN)).await;
    assert_eq!(login_page.status(), StatusCode::OK);
    let cookie = login_page
        .headers()
        .get_all(header::SET_COOKIE)
        .iter()
        .find_map(|v| {
            let text = v.to_str().ok()?;
            text.starts_with("tor-dev-csrf=")
                .then(|| text.split(';').next().unwrap_or_default().to_owned())
        })
        .unwrap();
    let html = text(login_page).await;
    let csrf = html
        .split("name=\"csrf_token\" value=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap();

    match phase.as_str() {
        "initial" => {
            // Invalid origin/CSRF is still rejected before any spray lookup.
            let rejected = send(
                &app,
                request(
                    "POST",
                    "/login",
                    &login_form(&known, csrf),
                    &cookie,
                    "https://evil.example",
                ),
            )
            .await;
            assert_eq!(rejected.status(), StatusCode::FORBIDDEN);

            for email in [&known, &unknown, &handle, &missing_handle] {
                let reply = send(
                    &app,
                    request("POST", "/login", &login_form(email, csrf), &cookie, ORIGIN),
                )
                .await;
                assert_eq!(reply.status(), StatusCode::TOO_MANY_REQUESTS);
                assert_eq!(reply.headers()[header::CACHE_CONTROL], "no-store");
                assert!(reply.headers().get(header::SET_COOKIE).is_none());
                let retry: u32 = reply.headers()[header::RETRY_AFTER]
                    .to_str()
                    .unwrap()
                    .parse()
                    .unwrap();
                assert!((1..=90).contains(&retry));
                let body = text(reply).await;
                assert!(!body.contains(email));
                assert!(!body.contains("password_hash"));
            }
        }
        "off" => {
            // An operator can turn off enforcement without changing a password or
            // erasing the source counter; original per-IP/account limits still apply.
            let resumed = send(
                &app,
                request("POST", "/login", &login_form(&known, csrf), &cookie, ORIGIN),
            )
            .await;
            assert_eq!(resumed.status(), StatusCode::SEE_OTHER);
            assert!(resumed
                .headers()
                .get_all(header::SET_COOKIE)
                .iter()
                .any(|v| v.to_str().unwrap_or("").starts_with("tor-dev-session=")));
            // Upper-case handle login resolves the same active account and clears
            // the submitted handle guard and the private account budget.
            let alias = send(
                &app,
                request(
                    "POST",
                    "/login",
                    &login_form(&handle.to_uppercase(), csrf),
                    &cookie,
                    ORIGIN,
                ),
            )
            .await;
            assert_eq!(alias.status(), StatusCode::SEE_OTHER);
            assert!(alias
                .headers()
                .get_all(header::SET_COOKIE)
                .iter()
                .any(|v| v.to_str().unwrap_or("").starts_with("tor-dev-session=")));

            // Eight wrong passwords total, not eight per alias. Varying the case
            // of the handle must not create another bucket.
            for i in 0..8 {
                let identity = if i % 2 == 0 {
                    known.clone()
                } else {
                    handle.to_uppercase()
                };
                let wrong = login_form(&identity, csrf)
                    .replace("StrongPasswordForAB02%21", "WrongPassword2026");
                let mut req = request("POST", "/login", &wrong, &cookie, ORIGIN);
                req.extensions_mut().insert(ConnectInfo(SocketAddr::from((
                    [198, 51, 100, 95 + (i % 2) as u8],
                    40002,
                ))));
                let denied = send(&app, req).await;
                assert_eq!(denied.status(), StatusCode::UNAUTHORIZED);
                assert!(denied.headers().get(header::SET_COOKIE).is_none());
            }
        }
        "observe" => {
            // Both public alias buckets still have room. Even a correct password
            // fails after the shared private budget is exhausted, with exactly
            // the same public response as a nonexistent account.
            let mut bodies = Vec::new();
            for identity in [&known, &handle, &unknown, &missing_handle] {
                let denied = send(
                    &app,
                    request(
                        "POST",
                        "/login",
                        &login_form(identity, csrf),
                        &cookie,
                        ORIGIN,
                    ),
                )
                .await;
                assert_eq!(denied.status(), StatusCode::UNAUTHORIZED);
                assert_eq!(denied.headers()[header::CACHE_CONTROL], "no-store");
                assert!(denied.headers().get(header::SET_COOKIE).is_none());
                assert!(denied.headers().get(header::RETRY_AFTER).is_none());
                let body = text(denied).await;
                assert!(!body.contains(&known));
                assert!(!body.contains(&handle));
                bodies.push(body);
            }
            assert!(bodies.windows(2).all(|pair| pair[0] == pair[1]));
        }
        "fence" => {
            // Test the observable source fence through its existing repository API.
            // Two aliases must count as distinct submitted targets even when both
            // are privately throttled. No SQL or new test-only repository API in web.
            let peer = [198, 51, 100, 97];
            let (fresh_ip, fresh_net) = signer.source(SocketAddr::from((peer, 40002)).ip());
            for i in 0..18 {
                let target = signer.target(&format!("fence-{nonce}-{}@example.invalid", i % 10));
                accounts
                    .record_spray_failure(&fresh_ip, &fresh_net, &target, true)
                    .await
                    .unwrap();
            }
            assert!(accounts
                .spray_retry_after(&fresh_ip)
                .await
                .unwrap()
                .is_none());
            for (index, identity) in [&known, &handle].into_iter().enumerate() {
                let mut req = request(
                    "POST",
                    "/login",
                    &login_form(identity, csrf),
                    &cookie,
                    ORIGIN,
                );
                req.extensions_mut()
                    .insert(ConnectInfo(SocketAddr::from((peer, 40002))));
                let denied = send(&app, req).await;
                assert_eq!(denied.status(), StatusCode::UNAUTHORIZED);
                assert!(denied.headers().get(header::SET_COOKIE).is_none());
                assert_eq!(
                    accounts
                        .spray_retry_after(&fresh_ip)
                        .await
                        .unwrap()
                        .is_some(),
                    index == 1
                );
            }
        }
        _ => unreachable!("validated fixture phase"),
    }

    if phase == "initial" {
        let nonce = nonce.to_string();
        for (next, mode) in [("off", "off"), ("observe", "observe"), ("fence", "enforce")] {
            isolated_env::run_in_child_with_env(
                &test,
                &[
                    ("TOR_AUTH_SPRAY_MODE", Some(mode)),
                    ("TOR_AUTH_SPRAY_KEY", Some(fixture_key.as_str())),
                    (PHASE, Some(next)),
                    (NONCE, Some(nonce.as_str())),
                ],
            );
        }
    }
    pool.close().await;
}
