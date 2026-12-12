//! Isolated SMTP -> HTTP and Chromium composition with disposable mailboxes.
use super::*;
use axum::extract::ConnectInfo;
use std::{net::SocketAddr, num::NonZeroU32};
use tor_contracts::auth::UserId;
use tor_mail::services::launch::LaunchFence;

const RESEND: &str = "/me/email-confirmation/resend";
const VERIFY: &str = "/confirm-email";

#[path = "resend_browser.rs"]
mod browser;

enum Mode {
    Automatic,
    Manual,
    Browser,
}

async fn request(
    app: &Router,
    method: &str,
    path: &str,
    cookie: &str,
    form: &str,
) -> (StatusCode, axum::http::HeaderMap, String) {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::ORIGIN, ORIGIN)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(header::COOKIE, cookie)
        .body(Body::from(form.to_owned()))
        .unwrap();
    request
        .extensions_mut()
        .insert(ConnectInfo(SocketAddr::from(([127, 0, 0, 1], 41007))));
    let response = tokio::time::timeout(Duration::from_secs(8), app.clone().oneshot(request))
        .await
        .unwrap()
        .unwrap();
    let status = response.status();
    let headers = response.headers().clone();
    let body = to_bytes(response.into_body(), 256 * 1024).await.unwrap();
    (status, headers, String::from_utf8(body.to_vec()).unwrap())
}

fn csrf(headers: &axum::http::HeaderMap, body: &str) -> (String, String) {
    let cookie = headers
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .find(|value| value.starts_with("tor-dev-csrf="))
        .unwrap()
        .split(';')
        .next()
        .unwrap();
    let form = body
        .split_once("name=\"csrf_token\" value=\"")
        .unwrap()
        .1
        .split('"')
        .next()
        .unwrap();
    (cookie.to_owned(), format!("csrf_token={form}"))
}

pub(super) async fn exercise(url: &str, app: &Router, fence: Arc<LaunchFence>) {
    exercise_case(url, app, fence.clone(), Mode::Automatic).await;
    exercise_case(url, app, fence.clone(), Mode::Manual).await;
    if std::env::var("GITHUB_ACTIONS").as_deref() == Ok("true")
        && std::env::var_os("TOR_ENOT_AUDIT_SHOTS").is_some_and(|path| !path.is_empty())
    {
        exercise_case(url, app, fence, Mode::Browser).await;
    }
}

async fn exercise_case(url: &str, app: &Router, fence: Arc<LaunchFence>, mode: Mode) {
    assert_eq!(
        url.rsplit_once('@').map(|(_, target)| target),
        Some("127.0.0.1:5432/tor_ci")
    );
    let catalog = tor_books::repositories::PgCatalog::connect(url)
        .await
        .unwrap();
    let accounts = PgAccounts::from_pool(catalog.pool().clone());
    let email = format!(
        "resend-{}@example.invalid",
        generate_session_token().to_ascii_lowercase()
    );
    let session = generate_session_token();
    let id = accounts
        .register_with_session(
            &email,
            "Registration resend fixture",
            &hash_password(PASSWORD).unwrap(),
            &session_token_digest(&session),
            NonZeroU32::new(3600).unwrap(),
        )
        .await
        .unwrap();
    let user_id = UserId::new(id).unwrap();
    let expired = generate_session_token();
    let digest = hex::encode(session_token_digest(&expired));
    pg(
        url,
        &format!(
            "INSERT INTO account_email_ownership
                 (user_id,address_sha256,mailbox_revision,outbox_id,generation,
                  challenge_sha256,issued_at,expires_at)
             SELECT id,sha256(convert_to(email_normalized,'UTF8')),mail_ownership_revision,
                    9223372036854775806,1,decode('{digest}','hex'),
                    statement_timestamp()-interval '31 minutes',
                    statement_timestamp()-interval '1 minute'
             FROM users WHERE id={id}"
        ),
    );
    let cookie_header = format!("tor-dev-session={session}");
    let (status, headers, page) = request(app, "GET", "/me", &cookie_header, "").await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains(RESEND));
    let (cookie, form) = csrf(&headers, &page);
    let account = format!("{cookie_header}; {cookie}");
    let expired_form = format!("{form}&token={expired}&mode=automatic");
    assert_eq!(
        request(app, "POST", VERIFY, &account, &expired_form)
            .await
            .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    if matches!(mode, Mode::Browser) {
        browser::run(app, "request", &session, &expired).await;
    } else {
        assert_eq!(
            request(app, "POST", RESEND, &account, &form).await.0,
            StatusCode::SEE_OTHER
        );
    }
    let proof = crate::auth::reset_queue::deliver_registration_resend(
        url,
        id,
        email,
        fence,
        Arc::new(profile_master_key().unwrap()),
    )
    .await;
    assert!(proof.as_str() != expired);
    let (status, headers, page) = request(app, "GET", VERIFY, "", "").await;
    assert_eq!(status, StatusCode::OK);
    assert!(!page.contains(proof.as_str()));
    let (scanner, scanner_csrf) = csrf(&headers, &page);
    let scanner_form = zeroize::Zeroizing::new(format!(
        "{scanner_csrf}&token={}&mode=automatic",
        proof.as_str()
    ));
    assert_eq!(
        request(app, "POST", VERIFY, &scanner, scanner_form.as_str())
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );

    assert!(accounts
        .verified_mail_delivery_address(user_id)
        .await
        .unwrap()
        .is_none());
    if matches!(mode, Mode::Manual | Mode::Browser) {
        let manual_form = zeroize::Zeroizing::new(format!(
            "{scanner_csrf}&token={}&mode=manual",
            proof.as_str()
        ));
        if matches!(mode, Mode::Browser) {
            browser::run(app, "confirm", &session, proof.as_str()).await;
        } else {
            let (status, headers, body) =
                request(app, "POST", VERIFY, &scanner, manual_form.as_str()).await;
            assert_eq!(status, StatusCode::OK);
            assert!(headers.get(header::SET_COOKIE).is_none());
            assert!(!body.contains(proof.as_str()));
        }
        assert_eq!(
            request(app, "POST", VERIFY, &scanner, manual_form.as_str())
                .await
                .0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
        assert_eq!(
            pg(
                url,
                &format!("SELECT count(*) FROM sessions WHERE user_id={id}"),
            ),
            "1"
        );
    } else {
        let form_with_proof =
            zeroize::Zeroizing::new(format!("{form}&token={}&mode=automatic", proof.as_str()));
        assert_eq!(
            request(app, "POST", VERIFY, &account, form_with_proof.as_str())
                .await
                .0,
            StatusCode::NO_CONTENT
        );
        assert_eq!(
            request(app, "POST", VERIFY, &account, form_with_proof.as_str())
                .await
                .0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }
    assert!(accounts
        .verified_mail_delivery_address(user_id)
        .await
        .unwrap()
        .is_some());
    let (status, _, page) = request(app, "GET", "/me", &account, "").await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("Электронная почта подтверждена."));
    assert!(!page.contains(RESEND));
    assert!(matches!(
        request(app, "POST", RESEND, &account, &form).await.0,
        StatusCode::TOO_MANY_REQUESTS | StatusCode::CONFLICT
    ));
    assert_eq!(
        pg(
            url,
            &format!(
                "SELECT count(*) FROM account_registration_resend_requests WHERE user_id={id}"
            )
        ),
        "1"
    );
    pg(
        url,
        &format!(
            "DELETE FROM mail_feedback_attempts USING mail_outbox
             WHERE outbox_id=mail_outbox.id AND recipient_user_id={id};
             DELETE FROM mail_send_reservations USING mail_outbox
             WHERE outbox_id=mail_outbox.id AND recipient_user_id={id};
             DELETE FROM users WHERE id={id}"
        ),
    );
    match mode {
        Mode::Automatic => println!("TOR_ENOT03_REGISTRATION_RESEND_SMTP_HTTP_OK"),
        Mode::Manual => println!("TOR_ENOT03_REGISTRATION_RESEND_SMTP_SIGNED_OUT_MANUAL_OK"),
        Mode::Browser => println!("TOR_ENOT03_REGISTRATION_RESEND_SMTP_CHROMIUM_OK"),
    }
}
