//! Explicit email confirmation, with a disposable proof fixture; never SMTP.
use super::{reset_queue::pg, *};
use std::num::NonZeroU32;
use tor_accounts::services::security::{generate_session_token, hash_password};
use tor_contracts::auth::UserId;

fn seed_proof(url: &str, id: i64, token: &str) {
    let digest = hex::encode(session_token_digest(token));
    pg(
        url,
        &format!(
            "INSERT INTO account_email_ownership
                (user_id,address_sha256,mailbox_revision,outbox_id,generation,
                 challenge_sha256,issued_at,expires_at)
             SELECT id,sha256(convert_to(email_normalized,'UTF8')),mail_ownership_revision,
                    id,1,decode('{digest}','hex'),clock_timestamp(),
                    clock_timestamp()+interval '29 minutes'
             FROM users WHERE id={id}"
        ),
    );
}

#[tokio::test]
#[ignore = "requires isolated PostgreSQL 18 tor_ci; no mail sender"]
async fn a_07_email_confirmation_http_automatic_and_manual_one_use_proof() {
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    assert!(url.starts_with("postgresql://tor_app:"));
    assert_eq!(
        url.rsplit_once('@').map(|(_, target)| target),
        Some("127.0.0.1:5432/tor_ci")
    );
    let catalog = PgCatalog::connect(&url).await.unwrap();
    let accounts = PgAccounts::from_pool(catalog.pool().clone());
    let app = tor_web::router_with_postgres_reading_auth(
        catalog.clone(),
        PgReader::new(catalog.pool().clone()),
        accounts.clone(),
        false,
        ORIGIN.to_owned(),
    );
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let alice = generate_session_token();
    let bob = generate_session_token();
    let email = format!("email-confirm-{nonce}@example.invalid");
    let hash = hash_password(OLD_PASSWORD).unwrap();
    let ttl = NonZeroU32::new(3600).unwrap();
    let alice_id = accounts
        .register_with_session(
            &email,
            "Email confirmation fixture",
            &hash,
            &session_token_digest(&alice),
            ttl,
        )
        .await
        .unwrap();
    let bob_id = accounts
        .register_with_session(
            &format!("email-other-{nonce}@example.invalid"),
            "Other confirmation fixture",
            &hash,
            &session_token_digest(&bob),
            ttl,
        )
        .await
        .unwrap();
    let user = UserId::new(alice_id).unwrap();
    let proof = generate_session_token();
    seed_proof(&url, alice_id, &proof);

    // Top-level mail links may not carry Strict session cookies. GET has
    // no account data or proof consumption; the explicit POST checks both.
    let page = send(&app, request("GET", "/confirm-email", "", "", ORIGIN)).await;
    assert_eq!(page.status(), StatusCode::OK);
    assert_eq!(page.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(page.headers()["x-robots-tag"], "noindex, nofollow");
    assert_eq!(page.headers()["x-frame-options"], "DENY");
    let csp = page.headers()["content-security-policy"].to_str().unwrap();
    assert!(csp.contains("script-src 'self'"));
    assert!(csp.contains("form-action 'self'"));
    assert!(csp.contains("connect-src 'self'"));
    assert!(!csp.contains("unsafe-inline"));
    let csrf_cookie = cookie(&page, "tor-dev-csrf=");
    let markup = html(page).await;
    assert!(!markup.contains(&email));
    assert!(!markup.contains(&proof));
    assert_eq!(markup.matches("<script").count(), 1);
    assert!(markup.contains("/assets/account-email-confirm.js"));
    let form = format!("token={proof}&csrf_token={}&mode=automatic", csrf(&markup));
    let manual = form.replace("mode=automatic", "mode=manual");
    let alice_cookies = format!("tor-dev-session={alice}; {csrf_cookie}");
    let bob_cookies = format!("tor-dev-session={bob}; {csrf_cookie}");

    let script = send(
        &app,
        request("GET", "/assets/account-email-confirm.js", "", "", ORIGIN),
    )
    .await;
    assert_eq!(script.status(), StatusCode::OK);
    assert_eq!(script.headers()[header::CACHE_CONTROL], "no-store");
    let source = html(script).await;
    assert!(source.contains("history.replaceState"));
    assert!(source.contains("input.value = code"));
    assert!(source.contains("fetch('/confirm-email'"));
    assert!(source.contains("mode: 'automatic'"));
    assert!(source.contains("credentials: 'same-origin'"));
    for forbidden in ["localStorage", "sessionStorage", ".submit("] {
        assert!(!source.contains(forbidden));
    }

    for (cookies, origin, expected) in [
        (csrf_cookie.as_str(), ORIGIN, StatusCode::UNAUTHORIZED),
        (
            alice_cookies.as_str(),
            "https://evil.invalid",
            StatusCode::FORBIDDEN,
        ),
        ("tor-dev-session=invalid", ORIGIN, StatusCode::FORBIDDEN),
        (
            bob_cookies.as_str(),
            ORIGIN,
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
    ] {
        let reply = send(
            &app,
            request("POST", "/confirm-email", &form, cookies, origin),
        )
        .await;
        assert_eq!(reply.status(), expected);
        assert_eq!(reply.headers()[header::CACHE_CONTROL], "no-store");
        assert!(!html(reply).await.contains(&proof));
    }
    assert!(accounts
        .verified_mail_delivery_address(user)
        .await
        .unwrap()
        .is_none());

    // A live but different account cannot consume the proof in either mode.
    let wrong_manual = send(
        &app,
        request("POST", "/confirm-email", &manual, &bob_cookies, ORIGIN),
    )
    .await;
    assert_eq!(wrong_manual.status(), StatusCode::UNPROCESSABLE_ENTITY);
    let no_mode = form.replace("&mode=automatic", "");
    let missing_mode = send(
        &app,
        request("POST", "/confirm-email", &no_mode, &csrf_cookie, ORIGIN),
    )
    .await;
    assert_eq!(missing_mode.status(), StatusCode::UNPROCESSABLE_ENTITY);

    let invalid = format!("token=invalid&csrf_token={}&mode=manual", csrf(&markup));
    let rejected = send(
        &app,
        request("POST", "/confirm-email", &invalid, &alice_cookies, ORIGIN),
    )
    .await;
    assert_eq!(rejected.status(), StatusCode::UNPROCESSABLE_ENTITY);
    // Expired proofs cannot be consumed, even by their correct owner.
    pg(
        &url,
        &format!(
            "UPDATE account_email_ownership SET issued_at=clock_timestamp()-interval '31 minutes',
             expires_at=clock_timestamp()-interval '2 minutes' WHERE user_id={alice_id}"
        ),
    );
    let expired = send(
        &app,
        request("POST", "/confirm-email", &form, &alice_cookies, ORIGIN),
    )
    .await;
    assert_eq!(expired.status(), StatusCode::UNPROCESSABLE_ENTITY);
    pg(
        &url,
        &format!("DELETE FROM account_email_ownership WHERE user_id={alice_id}"),
    );
    seed_proof(&url, alice_id, &proof);

    let (a, b) = tokio::join!(
        send(
            &app,
            request("POST", "/confirm-email", &form, &alice_cookies, ORIGIN),
        ),
        send(
            &app,
            request("POST", "/confirm-email", &form, &alice_cookies, ORIGIN),
        )
    );
    let mut statuses = [a.status().as_u16(), b.status().as_u16()];
    statuses.sort_unstable();
    assert_eq!(statuses, [204, 422]);
    for reply in [a, b] {
        assert!(reply.headers().get(header::SET_COOKIE).is_none());
        assert!(!html(reply).await.contains(&proof));
    }
    assert_eq!(
        accounts
            .verified_mail_delivery_address(user)
            .await
            .unwrap()
            .as_deref(),
        Some(email.as_str())
    );
    assert_eq!(
        accounts
            .active_session_user(&session_token_digest(&alice))
            .await
            .unwrap(),
        Some(alice_id)
    );
    assert_eq!(
        pg(
            &url,
            &format!("SELECT count(*) FROM sessions WHERE user_id={alice_id}"),
        ),
        "1"
    );
    // A different device, without any account cookie, can explicitly
    // confirm the same kind of bearer proof but never automatically.
    let other_proof = generate_session_token();
    seed_proof(&url, bob_id, &other_proof);
    let other_user = UserId::new(bob_id).unwrap();
    let auto_other = format!(
        "token={other_proof}&csrf_token={}&mode=automatic",
        csrf(&markup)
    );
    let manual_other = auto_other.replace("mode=automatic", "mode=manual");
    let refused = send(
        &app,
        request("POST", "/confirm-email", &auto_other, &csrf_cookie, ORIGIN),
    )
    .await;
    assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
    assert!(accounts
        .verified_mail_delivery_address(other_user)
        .await
        .unwrap()
        .is_none());
    let refused = send(
        &app,
        request("POST", "/confirm-email", &manual_other, "", ORIGIN),
    )
    .await;
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    let (a, b) = tokio::join!(
        send(
            &app,
            request(
                "POST",
                "/confirm-email",
                &manual_other,
                &csrf_cookie,
                ORIGIN
            ),
        ),
        send(
            &app,
            request(
                "POST",
                "/confirm-email",
                &manual_other,
                &csrf_cookie,
                ORIGIN
            ),
        )
    );
    let mut statuses = [a.status().as_u16(), b.status().as_u16()];
    statuses.sort_unstable();
    assert_eq!(statuses, [200, 422]);
    for reply in [a, b] {
        assert!(reply.headers().get(header::SET_COOKIE).is_none());
        assert!(!html(reply).await.contains(&other_proof));
    }
    assert!(accounts
        .verified_mail_delivery_address(other_user)
        .await
        .unwrap()
        .is_some());
    assert_eq!(
        pg(
            &url,
            &format!("SELECT count(*) FROM sessions WHERE user_id IN ({alice_id},{bob_id})"),
        ),
        "2"
    );
    pg(
        &url,
        &format!("DELETE FROM users WHERE id IN ({alice_id},{bob_id})"),
    );
}

#[tokio::test]
#[ignore = "requires isolated PostgreSQL 18 tor_ci; no mail sender"]
async fn a_07_email_resend_http_is_bounded_and_disappears_after_confirmation() {
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    assert!(url.starts_with("postgresql://tor_app:"));
    assert_eq!(
        url.rsplit_once('@').map(|(_, target)| target),
        Some("127.0.0.1:5432/tor_ci")
    );
    let key = "4f".repeat(32);
    if isolated_env::ran_in_child_with_env(
        "email_confirmation::a_07_email_resend_http_is_bounded_and_disappears_after_confirmation",
        &[
            ("TOR_PASSWORD_RESET_ENABLED", Some("1")),
            ("TOR_PASSWORD_RESET_QUEUE_ENABLED", Some("1")),
            ("TOR_MAIL_DISPATCH_WORKER_ENABLED", Some("1")),
            ("TOR_MAIL_CAPTURE_REGISTRATION", Some("1")),
            ("TOR_MAIL_REGISTRATION_DISPATCH_ENABLED", Some("1")),
            ("TOR_MAIL_QUOTA_KEY", Some(key.as_str())),
        ],
    ) {
        return;
    }
    let catalog = PgCatalog::connect(&url).await.unwrap();
    let accounts = PgAccounts::from_pool(catalog.pool().clone());
    let app = tor_web::router_with_postgres_reading_auth(
        catalog.clone(),
        PgReader::new(catalog.pool().clone()),
        accounts.clone(),
        false,
        ORIGIN.to_owned(),
    );
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let token = generate_session_token();
    let email = format!("email-resend-{nonce}@example.invalid");
    let id = accounts
        .register_with_session(
            &email,
            "Email resend fixture",
            &hash_password(OLD_PASSWORD).unwrap(),
            &session_token_digest(&token),
            NonZeroU32::new(3600).unwrap(),
        )
        .await
        .unwrap();
    let session = format!("tor-dev-session={token}");
    let page = send(&app, request("GET", "/me", "", &session, ORIGIN)).await;
    assert_eq!(page.status(), StatusCode::OK);
    let csrf_cookie = cookie(&page, "tor-dev-csrf=");
    let markup = html(page).await;
    let route = "/me/email-confirmation/resend";
    assert!(markup.contains("action=\"/me/email-confirmation/resend\""));
    let form = format!("csrf_token={}", csrf(&markup));
    let cookies = format!("{session}; {csrf_cookie}");
    for (bad_cookies, origin, expected) in [
        (csrf_cookie.as_str(), ORIGIN, StatusCode::UNAUTHORIZED),
        (
            cookies.as_str(),
            "https://evil.invalid",
            StatusCode::FORBIDDEN,
        ),
        (session.as_str(), ORIGIN, StatusCode::FORBIDDEN),
    ] {
        let rejected = send(&app, request("POST", route, &form, bad_cookies, origin)).await;
        assert_eq!(rejected.status(), expected);
    }
    let forged = format!("{form}&email=other%40example.invalid");
    assert_eq!(
        send(&app, request("POST", route, &forged, &cookies, ORIGIN))
            .await
            .status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );

    // Router construction does not start the handoff or a sender. Repeated
    // valid HTTP commands must still admit only one durable reference.
    let mut admitted = 0;
    for _ in 0..50 {
        let reply = send(&app, request("POST", route, &form, &cookies, ORIGIN)).await;
        match reply.status() {
            StatusCode::SEE_OTHER => admitted += 1,
            StatusCode::TOO_MANY_REQUESTS | StatusCode::CONFLICT => {}
            status => panic!("unexpected resend response: {status}"),
        }
        assert_eq!(reply.headers()[header::CACHE_CONTROL], "no-store");
    }
    assert_eq!(admitted, 1);
    let count =
        format!("SELECT count(*) FROM account_registration_resend_requests WHERE user_id={id}");
    assert_eq!(pg(&url, &count), "1");
    assert_eq!(
        pg(
            &url,
            &format!("SELECT count(*) FROM mail_outbox WHERE recipient_user_id={id}")
        ),
        "0"
    );
    let waiting = send(&app, request("GET", "/me", "", &cookies, ORIGIN)).await;
    let waiting = html(waiting).await;
    assert!(waiting.contains("Запрос принят. Отправка ещё не подтверждена."));
    assert!(!waiting.contains("action=\"/me/email-confirmation/resend\""));

    let proof = generate_session_token();
    seed_proof(&url, id, &proof);
    let confirm = format!("token={proof}&{form}&mode=automatic");
    assert_eq!(
        send(
            &app,
            request("POST", "/confirm-email", &confirm, &cookies, ORIGIN),
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    let verified = send(&app, request("GET", "/me", "", &cookies, ORIGIN)).await;
    let verified = html(verified).await;
    assert!(verified.contains("Электронная почта подтверждена."));
    assert!(!verified.contains("action=\"/me/email-confirmation/resend\""));
    assert!(!verified.contains("Отправить письмо повторно"));
    let stale = send(&app, request("POST", route, &form, &cookies, ORIGIN)).await;
    assert!(matches!(
        stale.status(),
        StatusCode::TOO_MANY_REQUESTS | StatusCode::CONFLICT
    ));
    assert_eq!(pg(&url, &count), "1");
    assert!(accounts
        .pending_registration_resend_intents(100)
        .await
        .unwrap()
        .iter()
        .all(|request| request.recipient.get() != id));
    pg(&url, &format!("DELETE FROM users WHERE id={id}"));
}
