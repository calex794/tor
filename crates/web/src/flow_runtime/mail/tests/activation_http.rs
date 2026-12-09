//! Real router + disposable PostgreSQL + managed fence. No provider traffic:
//! the fixture profile uses key version 2, whereas the CI loader uses 1.
use super::*;
use axum::{
    body::{to_bytes, Body},
    http::{header, Request, StatusCode},
    Extension, Router,
};
use std::process::Command;
use tor_accounts::services::security::{
    generate_session_token, hash_password, session_token_digest,
};
use tor_mail::{
    domain::{cost::MonthUsage, quota::identity::QuotaKeySigner},
    repositories::cost::{admin::MonthReconciliation, PgMailCost},
};
use tower::ServiceExt;

const ORIGIN: &str = "http://127.0.0.1:3098";
const REVIEW: &str = "/odmen/system-mail/activation/review";
const CONFIRM: &str = "/odmen/system-mail/activation/confirm";
const PASSWORD: &str = "FixtureManagedMailPassword";

fn pg(url: &str, sql: &str) -> String {
    assert!(url.starts_with("postgresql://tor_app:") && url.ends_with("/tor_ci"));
    let result = Command::new("psql")
        .args([
            "-XAtq",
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
            "-c statement_timeout=8000 -c lock_timeout=5000",
        )
        .output()
        .unwrap();
    assert!(result.status.success(), "fixture SQL failed");
    String::from_utf8(result.stdout).unwrap().trim().to_owned()
}

async fn post(
    app: &Router,
    path: &str,
    session: &str,
    csrf: &str,
    form: String,
) -> (StatusCode, String) {
    let request = Request::builder()
        .method("POST")
        .uri(path)
        .header(header::ORIGIN, ORIGIN)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(
            header::COOKIE,
            format!("tor-dev-session={session}; tor-dev-csrf={csrf}"),
        )
        .body(Body::from(form))
        .unwrap();
    let response = tokio::time::timeout(Duration::from_secs(8), app.clone().oneshot(request))
        .await
        .unwrap()
        .unwrap();
    let status = response.status();
    let body = to_bytes(response.into_body(), 256 * 1024).await.unwrap();
    (status, String::from_utf8(body.to_vec()).unwrap())
}

fn challenge(html: &str) -> String {
    let value = html.split_once("name=\"challenge\" value=\"").unwrap().1;
    let value = value.split_once('"').unwrap().0;
    assert_eq!(value.len(), 64);
    assert!(value.bytes().all(|b| b.is_ascii_hexdigit()));
    value.to_owned()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable tor_ci PostgreSQL and public CI-only master key"]
async fn managed_mail_activation_http_pg() {
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    assert_eq!(
        std::env::var("TOR_POSTBOX_PROFILE_KEY_VERSION").as_deref(),
        Ok("1")
    );
    assert_eq!(
        std::env::var("TOR_POSTBOX_PROFILE_MASTER_KEY").as_deref(),
        Ok("BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc=")
    );
    let catalog = tor_books::repositories::PgCatalog::connect(&url)
        .await
        .unwrap();
    let pool = catalog.pool().clone();
    let accounts = PgAccounts::from_pool(pool.clone());
    let app = crate::router_with_postgres_reading_auth(
        catalog,
        tor_reading::repositories::PgReader::new(pool.clone()),
        accounts,
        false,
        ORIGIN.to_owned(),
    );
    let nonce = generate_session_token();
    let recipient = format!("managed-{}@example.invalid", nonce.to_ascii_lowercase());
    let password_hash = hash_password(PASSWORD).unwrap();
    let actor: i64 = pg(
        &url,
        &format!(
            "INSERT INTO users(email_normalized,display_name,password_hash)
         VALUES('{recipient}','Managed mail fixture','{password_hash}') RETURNING id"
        ),
    )
    .parse()
    .unwrap();
    pg(
        &url,
        &format!(
        "INSERT INTO account_roles(user_id,role,is_active) VALUES({actor},'administrator',true)"
    ),
    );
    let session = generate_session_token();
    let other_session = generate_session_token();
    let csrf = generate_session_token();
    let digest = session_token_digest(&session);
    for token in [&session, &other_session] {
        let hash = hex::encode(session_token_digest(token));
        pg(
            &url,
            &format!(
                "INSERT INTO sessions(token_hash,user_id,expires_at)
             VALUES(decode('{hash}','hex'),{actor},clock_timestamp()+interval '1 day')"
            ),
        );
    }
    // Shape-valid encrypted fixture with mismatched version, not a credential.
    // Even an accidentally reached probe fails before opening a connection.
    pg(
        &url,
        "UPDATE mail_cost_policy SET enabled=false,warning_1=10000,warning_2=30000,
         news_pause=40000,monthly_limit=50000 WHERE singleton;
         UPDATE mail_postbox_profile SET revision=revision+1,identity_id='managed-fixture',
           sender='sender@example.invalid',key_version=2,nonce=decode(repeat('00',12),'hex'),
           ciphertext=decode(repeat('00',32),'hex'),saved_at=clock_timestamp() WHERE singleton;
         DELETE FROM mail_cost_months",
    );
    let month = pg(
        &url,
        "SELECT date_trunc('month',clock_timestamp() AT TIME ZONE 'Europe/Moscow')::date",
    );
    let known: i64 = pg(
        &url,
        &format!(
            "SELECT count(*) FROM (
         SELECT outbox_id,generation FROM mail_send_reservations
         WHERE reserved_at>=('{month}'::date::timestamp AT TIME ZONE 'Europe/Moscow')
         UNION SELECT outbox_id,generation FROM mail_feedback_attempts
         WHERE reserved_at>=('{month}'::date::timestamp AT TIME ZONE 'Europe/Moscow')) known"
        ),
    )
    .parse()
    .unwrap();
    let cost = PgMailCost::new(pool.clone());
    let revision = cost.admin_view(&digest).await.unwrap().revision;
    let evidence = [17; 32];
    cost.admin_reconcile_month(
        &digest,
        revision,
        &MonthReconciliation {
            usage: MonthUsage {
                month_start: month,
                free_allowance: 0,
                baseline_kopecks: 0,
                rate_per_thousand: 8032,
                reserved_attempts: known,
            },
            evidence_sha256: evidence,
        },
    )
    .await
    .unwrap();
    let launch = PgMailLaunch::new(pool);
    let stopped = launch.snapshot().await.unwrap().unwrap();
    let revision = stopped.policy_revision();
    let fence = Arc::new(LaunchFence::new());
    let test = Arc::new(TestRuntime {
        recipient: recipient.clone(),
        sender: OperatorTestSender::new(
            launch.clone(),
            fence.clone(),
            Arc::new(profile_master_key().unwrap()),
            Arc::new(QuotaKeySigner::from_hex(&"4f".repeat(32)).unwrap()),
            recipient.clone(),
        ),
    });
    let mail = ManagedMail::spawn(fence, Some(test), |mut stop| async move {
        if !*stop.borrow() {
            let _ = stop.changed().await;
        }
    });
    let managed = app.clone().layer(Extension(mail.control()));
    let review = |mode: &str, rev: i64| format!("csrf_token={csrf}&revision={rev}&mode={mode}");
    let confirm = |nonce: &str, mode: &str, proof: &[u8; 32], password: &str| {
        format!(
        "csrf_token={csrf}&challenge={nonce}&evidence_sha256={}&reviewed=yes&current_password={password}&mode={mode}",
        hex::encode(proof)
    )
    };
    assert_eq!(
        post(
            &managed,
            REVIEW,
            &session,
            &csrf,
            review("operator_test", revision - 1)
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    let (status, html) = post(
        &managed,
        REVIEW,
        &session,
        &csrf,
        review("operator_test", revision),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let first = challenge(&html);
    assert!(html.contains("Обычная очередь не включится"));
    assert!(!html.contains(PASSWORD));
    let wrong = [
        (
            &other_session,
            confirm(&first, "operator_test", &evidence, PASSWORD),
            StatusCode::CONFLICT,
        ),
        (
            &session,
            confirm(&first, "dispatch", &evidence, PASSWORD),
            StatusCode::CONFLICT,
        ),
        (
            &session,
            confirm(&first, "operator_test", &[19; 32], PASSWORD),
            StatusCode::CONFLICT,
        ),
        (
            &session,
            confirm(&first, "operator_test", &evidence, "wrong-password"),
            StatusCode::UNAUTHORIZED,
        ),
    ];
    for (token, form, expected) in wrong {
        assert_eq!(
            post(&managed, CONFIRM, token, &csrf, form).await.0,
            expected
        );
    }
    // A second review revokes the first. Replayed confirmation cannot
    // use the new review, even for the same live administrator.
    let (status, html) = post(
        &managed,
        REVIEW,
        &session,
        &csrf,
        review("operator_test", revision),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let second = challenge(&html);
    assert_ne!(first, second);
    assert_eq!(
        post(
            &managed,
            CONFIRM,
            &session,
            &csrf,
            confirm(&first, "operator_test", &evidence, PASSWORD)
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    // Stop while still disabled must revoke the local challenge even when
    // the durable revision does not change.
    assert_eq!(
        post(
            &managed,
            "/odmen/system-mail/stop",
            &session,
            &csrf,
            format!("csrf_token={csrf}")
        )
        .await
        .0,
        StatusCode::SEE_OTHER
    );
    assert_eq!(
        post(
            &managed,
            CONFIRM,
            &session,
            &csrf,
            confirm(&second, "operator_test", &evidence, PASSWORD)
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    let (status, html) = post(
        &managed,
        REVIEW,
        &session,
        &csrf,
        review("dispatch", revision),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let third = challenge(&html);
    assert!(html.contains("name=\"delivery_code\""));
    // A correctly authenticated direct POST cannot skip the delivery proof.
    // The test profile cannot connect; both requests must fail before SMTP.
    for extra in [String::new(), format!("&delivery_code={}", "ab".repeat(32))] {
        assert_eq!(
            post(
                &managed,
                CONFIRM,
                &session,
                &csrf,
                confirm(&third, "dispatch", &evidence, PASSWORD) + &extra
            )
            .await
            .0,
            StatusCode::CONFLICT
        );
    }
    mail.stop_handle().request_stop();
    assert_eq!(
        post(
            &managed,
            CONFIRM,
            &session,
            &csrf,
            confirm(&third, "dispatch", &evidence, PASSWORD)
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        post(
            &managed,
            REVIEW,
            &session,
            &csrf,
            review("dispatch", revision)
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    assert!(mail.drain().await);
    // A restarted process has no authority even with the same DB/session.
    let restarted = ManagedMail::spawn(Arc::new(LaunchFence::new()), None, |mut stop| async move {
        if !*stop.borrow() {
            let _ = stop.changed().await;
        }
    });
    let restarted_app = app.clone().layer(Extension(restarted.control()));
    assert_eq!(
        post(
            &restarted_app,
            CONFIRM,
            &session,
            &csrf,
            confirm(&third, "dispatch", &evidence, PASSWORD)
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        post(
            &restarted_app,
            REVIEW,
            &session,
            &csrf,
            review("operator_test", revision)
        )
        .await
        .0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert!(restarted.drain().await);
    assert!(launch.snapshot().await.unwrap().unwrap() == stopped);
    assert_eq!(
        pg(
            &url,
            &format!(
                "SELECT count(*) FROM mail_launch_activation_audit WHERE actor_user_id={actor}"
            )
        ),
        "0"
    );
    assert_eq!(
        pg(
            &url,
            &format!("SELECT count(*) FROM mail_outbox WHERE recipient_user_id={actor}")
        ),
        "0"
    );
    #[cfg(feature = "test-mail-loopback")]
    positive::exercise(positive::Scenario {
        app: &app,
        url: &url,
        actor,
        session: &session,
        csrf: &csrf,
        recipient: &recipient,
        launch: &launch,
        evidence: &evidence,
        known,
    })
    .await;
    pg(
        &url,
        &format!(
            "UPDATE mail_postbox_profile SET identity_id=NULL,sender=NULL,key_version=NULL,
         nonce=NULL,ciphertext=NULL,saved_at=NULL WHERE singleton;
         DELETE FROM mail_cost_months;
         DELETE FROM account_roles WHERE user_id={actor};
         DELETE FROM users WHERE id={actor}"
        ),
    );
}

#[cfg(feature = "test-mail-loopback")]
mod positive;
#[cfg(feature = "test-mail-loopback")]
mod resend;
