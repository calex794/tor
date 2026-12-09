use super::*;
use std::{process::Command, time::Duration};
use tor_contracts::{
    auth::UserId,
    mail::{MailIntent, MailPurpose},
    paid_delivery::PositiveId,
};
use tor_mail::{domain::quota::identity::QuotaKeySigner, repositories::PgMailQueue};

pub(super) fn pg(url: &str, sql: &str) -> String {
    assert!(url.starts_with("postgresql://tor_app:"));
    assert_eq!(
        url.rsplit_once('@').map(|(_, target)| target),
        Some("127.0.0.1:5432/tor_ci")
    );
    let output = Command::new("psql")
        .args([
            "-X",
            "-A",
            "-t",
            "-q",
            "-v",
            "ON_ERROR_STOP=1",
            "--dbname",
            url,
            "--command",
            sql,
        ])
        .env("PGCONNECT_TIMEOUT", "5")
        .env(
            "PGOPTIONS",
            "-c statement_timeout=3000 -c lock_timeout=3000",
        )
        .output()
        .expect("disposable PostgreSQL fixture requires psql");
    assert!(output.status.success(), "fixture SQL failed");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

fn app(catalog: &PgCatalog, accounts: &PgAccounts) -> Router {
    tor_web::router_with_postgres_reading_auth(
        catalog.clone(),
        PgReader::new(catalog.pool().clone()),
        accounts.clone(),
        false,
        ORIGIN.to_owned(),
    )
}

#[tokio::test]
#[ignore = "requires isolated PostgreSQL 18 tor_ci; no mail sender"]
async fn a_07_reset_queue_http_generic_ack_and_restart_handoff() {
    let key = "4f".repeat(32);
    if !isolated_env::configured_child_ready(
        "reset_queue::a_07_reset_queue_http_generic_ack_and_restart_handoff",
        &[
            ("TOR_AUTH_ENABLED", "1"),
            ("TOR_PASSWORD_RESET_ENABLED", "1"),
            ("TOR_PASSWORD_RESET_QUEUE_ENABLED", "1"),
            ("TOR_MAIL_QUOTA_KEY", key.as_str()),
            ("TOR_RESET_SENDMAIL", "/bin/false"),
            ("TOR_RESET_MAIL_FROM", "noreply@example.invalid"),
        ],
        &[],
    ) {
        return;
    }
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    assert!(url.starts_with("postgresql://tor_app:"));
    assert_eq!(
        url.rsplit_once('@').map(|(_, target)| target),
        Some("127.0.0.1:5432/tor_ci")
    );
    let catalog = PgCatalog::connect(&url).await.unwrap();
    let accounts = PgAccounts::from_pool(catalog.pool().clone());
    let db = accounts.pool();
    // Check the invalid key in a separate process before the working queue.
    tokio::task::spawn_blocking(|| {
        isolated_env::run_child(
            "reset_queue::invalid_quota_child",
            &[("TOR_MAIL_QUOTA_KEY", "")],
            &[],
        );
    })
    .await
    .expect("invalid queue fixture must execute");

    let app = app(&catalog, &accounts);
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let email = format!("reset-http-{nonce}@example.invalid");
    let user = accounts
        .insert_user(&email, "Reset fixture", "$argon2id$fixture")
        .await
        .unwrap();
    let old_proof = session_token_digest(&format!("existing-reset-http-{nonce}"));
    assert!(accounts
        .issue_password_reset(user, "$argon2id$fixture", &old_proof)
        .await
        .unwrap());

    let page = send(&app, request("GET", "/forgot-password", "", "", ORIGIN)).await;
    assert_eq!(page.status(), StatusCode::OK);
    let cookies = cookie(&page, "tor-dev-csrf=");
    let markup = html(page).await;
    let token = csrf(&markup);
    let form = format!("email={}&csrf_token={token}", email.replace('@', "%40"));
    let bad_origin = send(
        &app,
        request(
            "POST",
            "/forgot-password",
            &form,
            &cookies,
            "https://evil.invalid",
        ),
    )
    .await;
    assert_eq!(bad_origin.status(), StatusCode::FORBIDDEN);
    let missing_csrf = send(&app, request("POST", "/forgot-password", &form, "", ORIGIN)).await;
    assert_eq!(missing_csrf.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        pg(
            &url,
            &format!(
                "SELECT count(*) FROM account_password_reset_mail_requests WHERE user_id={user}"
            ),
        ),
        "0"
    );

    let mut known = from_peer(
        request("POST", "/forgot-password", &form, &cookies, ORIGIN),
        [192, 0, 2, 7],
    );
    known
        .headers_mut()
        .insert("x-real-ip", HeaderValue::from_static("203.0.113.99"));
    let known = send(&app, known).await;
    let unknown = format!("email=absent-{nonce}%40example.invalid&csrf_token={token}");
    let unknown = send(
        &app,
        from_peer(
            request("POST", "/forgot-password", &unknown, &cookies, ORIGIN),
            [192, 0, 2, 7],
        ),
    )
    .await;
    assert_eq!(known.status(), StatusCode::OK);
    assert_eq!(unknown.status(), StatusCode::OK);
    assert_eq!(known.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(
        known.headers()[header::CACHE_CONTROL],
        unknown.headers()[header::CACHE_CONTROL]
    );
    assert_eq!(html(known).await, html(unknown).await);

    let event_id = tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            let pending = accounts
                .pending_password_reset_mail_intents(100)
                .await
                .unwrap();
            if let Some(intent) = pending.iter().find(|intent| intent.recipient.get() == user) {
                break intent.event_id.get();
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("bounded ingress must commit a source");
    let intent = MailIntent {
        purpose: MailPurpose::PasswordReset,
        event_id: PositiveId::new(event_id).unwrap(),
        recipient: UserId::new(user).unwrap(),
    };
    let (evidence, address) = accounts
        .resolve_password_reset_mail_request(intent)
        .await
        .unwrap()
        .unwrap();
    let signer = QuotaKeySigner::from_hex(&key).unwrap();
    let expected = signer
        .keys(&email, Some("192.0.2.7".parse().unwrap()))
        .unwrap()
        .password_reset_source();
    assert!(evidence.source == expected);
    assert_eq!(address, email);

    // Reproduce a committed enqueue with a lost source acknowledgement.
    let queue = PgMailQueue::new(db.clone());
    assert!(queue.enqueue(intent).await.unwrap());
    let worker =
        tor_web::flow_runtime::start_password_reset_handoff(Some(accounts.clone())).unwrap();
    tokio::time::timeout(Duration::from_secs(12), async {
        loop {
            let forwarded = pg(
                &url,
                &format!(
                    "SELECT forwarded_at IS NOT NULL FROM account_password_reset_mail_requests \
                     WHERE id={event_id}"
                ),
            );
            if forwarded == "t" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("handoff must recover a lost acknowledgement");
    worker.abort();
    let _ = worker.await;
    assert_eq!(
        pg(
            &url,
            &format!(
                "SELECT count(*) FROM mail_outbox WHERE purpose='password_reset' \
                 AND event_id={event_id} AND recipient_user_id={user} AND status='pending'"
            ),
        ),
        "1"
    );
    assert_eq!(
        pg(
            &url,
            &format!("SELECT count(*) FROM password_reset_tokens WHERE user_id={user}"),
        ),
        "1"
    );
    assert!(accounts
        .live_reset_password_hash(&old_proof)
        .await
        .unwrap()
        .is_some());
    pg(&url, &format!("DELETE FROM users WHERE id={user}"));
}

#[tokio::test]
#[ignore = "requires isolated PostgreSQL 18 tor_ci; no mail sender"]
async fn a_07_registration_handoff_restarts_without_duplicate_or_charge() {
    let key = "4f".repeat(32);
    if !isolated_env::configured_child_ready(
        "reset_queue::a_07_registration_handoff_restarts_without_duplicate_or_charge",
        &[
            ("TOR_AUTH_ENABLED", "1"),
            ("TOR_PASSWORD_RESET_ENABLED", "1"),
            ("TOR_PASSWORD_RESET_QUEUE_ENABLED", "1"),
            ("TOR_MAIL_QUOTA_KEY", key.as_str()),
            ("TOR_MAIL_CAPTURE_REGISTRATION", "1"),
            ("TOR_MAIL_REGISTRATION_DISPATCH_ENABLED", "1"),
        ],
        &[],
    ) {
        return;
    }
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    assert!(url.starts_with("postgresql://tor_app:"));
    assert_eq!(
        url.rsplit_once('@').map(|(_, target)| target),
        Some("127.0.0.1:5432/tor_ci")
    );
    let catalog = PgCatalog::connect(&url).await.unwrap();
    let accounts = PgAccounts::from_pool(catalog.pool().clone());
    let signer = QuotaKeySigner::from_hex(&key).unwrap();
    let queue = PgMailQueue::new(accounts.pool().clone());
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let mut ids = Vec::new();
    for index in 0..3 {
        let address = format!("signup-handoff-{nonce}-{index}@example.invalid");
        let id = accounts
            .insert_user(&address, "Signup fixture", "$argon2id$fixture")
            .await
            .unwrap();
        let evidence = signer.keys(&address, None).unwrap().signup_source();
        let recipient = hex::encode(evidence.recipient_key);
        let binding = hex::encode(evidence.key_binding);
        pg(
            &url,
            &format!(
                "INSERT INTO account_registration_mail_sources
                   (user_id,recipient_key,key_binding)
                 VALUES({id},decode('{recipient}','hex'),decode('{binding}','hex'))"
            ),
        );
        ids.push(id);
    }
    let intent = MailIntent {
        purpose: MailPurpose::RegistrationConfirmation,
        event_id: PositiveId::new(ids[0]).unwrap(),
        recipient: UserId::new(ids[0]).unwrap(),
    };
    // Crash window: the queue committed, but the source acknowledgement did not.
    assert!(queue.enqueue(intent).await.unwrap());
    pg(
        &url,
        &format!(
            "UPDATE users SET email_normalized='changed-{nonce}@example.invalid' WHERE id={}",
            ids[2]
        ),
    );
    // The existing handoff task handles both purposes; no SMTP worker exists.
    for _ in 0..2 {
        let task =
            tor_web::flow_runtime::start_password_reset_handoff(Some(accounts.clone())).unwrap();
        tokio::time::timeout(Duration::from_secs(12), async {
            loop {
                let forwarded = pg(
                    &url,
                    &format!(
                        "SELECT count(*) FROM account_registration_mail_sources
                         WHERE user_id IN ({},{}) AND forwarded_at IS NOT NULL",
                        ids[0], ids[1]
                    ),
                );
                if forwarded == "2" {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        })
        .await
        .expect("registration handoff must acknowledge the committed references");
        task.abort();
        let _ = task.await;
    }
    let users = format!("{},{},{}", ids[0], ids[1], ids[2]);
    assert_eq!(
        pg(
            &url,
            &format!(
                "SELECT count(*) FROM mail_outbox WHERE purpose='registration_confirmation'
                 AND recipient_user_id IN ({users}) AND status='pending'"
            ),
        ),
        "2"
    );
    assert_eq!(
        pg(
            &url,
            &format!(
                "SELECT count(*) FROM mail_send_reservations r
                 JOIN mail_outbox m ON m.id=r.outbox_id
                 WHERE m.purpose='registration_confirmation'
                   AND m.recipient_user_id IN ({users})"
            ),
        ),
        "0"
    );
    assert_eq!(
        pg(
            &url,
            &format!("SELECT count(*) FROM account_email_ownership WHERE user_id IN ({users})"),
        ),
        "0"
    );
    pg(&url, &format!("DELETE FROM users WHERE id IN ({users})"));
}

#[tokio::test]
#[ignore = "private child of the password reset queue fixture"]
async fn invalid_quota_child() {
    if !isolated_env::selected_child("reset_queue::invalid_quota_child") {
        return;
    }
    assert_eq!(std::env::var("TOR_MAIL_QUOTA_KEY").as_deref(), Ok(""));
    assert_eq!(
        std::env::var("TOR_RESET_SENDMAIL").as_deref(),
        Ok("/bin/false")
    );
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    assert!(url.starts_with("postgresql://tor_app:"));
    assert_eq!(
        url.rsplit_once('@').map(|(_, target)| target),
        Some("127.0.0.1:5432/tor_ci")
    );
    let catalog = PgCatalog::connect(&url).await.unwrap();
    let accounts = PgAccounts::from_pool(catalog.pool().clone());
    // Invalid queue configuration must not fall through to the local MTA.
    let unavailable = app(&catalog, &accounts);
    let disabled = send(
        &unavailable,
        request("GET", "/forgot-password", "", "", ORIGIN),
    )
    .await;
    assert!(html(disabled).await.contains("временно недоступно"));
    assert!(tor_web::flow_runtime::start_password_reset_handoff(Some(accounts.clone())).is_none());
}
