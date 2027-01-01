//! G-07/S066: real HTTP and disposable PG acceptance of administrator retries.
use axum::{
    body::{to_bytes, Body},
    http::{header, Request, StatusCode},
    Router,
};
use std::{
    env,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};
use tor_accounts::{
    repositories::PgAccounts,
    services::security::{generate_session_token, session_token_digest},
};
use tor_books::repositories::PgCatalog;
use tor_reading::repositories::PgReader;
use tower::ServiceExt;

const ORIGIN: &str = "http://127.0.0.1:3098";

fn pg(url: &str, sql: &str) -> String {
    assert!(url.starts_with("postgresql://tor_app:") && url.ends_with("/tor_ci"));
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
            "-c statement_timeout=8000 -c lock_timeout=5000",
        )
        .output()
        .expect("disposable PostgreSQL fixture requires psql");
    assert!(
        output.status.success(),
        "SQL failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

/// Test PostgreSQL trigger enforcement without adding a new web-crate dependency.
fn pg_audit_mutation_rejected(url: &str, sql: &str) {
    assert!(url.starts_with("postgresql://tor_app:") && url.ends_with("/tor_ci"));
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
            "-c statement_timeout=8000 -c lock_timeout=5000",
        )
        .output()
        .expect("disposable PostgreSQL audit fixture requires psql");
    assert!(
        !output.status.success(),
        "unauthorized mutation of retry audit unexpectedly succeeded"
    );
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("append-only"),
        "expected audit immutability trigger error; got: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn dead_event(url: &str, key: &str) -> String {
    pg(
        url,
        &format!(
            "INSERT INTO outbox_events (
                event_type,schema_version,aggregate_kind,aggregate_id,
                dedupe_key,payload,required_consumers,attempts,lease_epoch,dead_at)
             VALUES ('ChapterPublished',1,'chapter',987654321,'{key}',
                     jsonb_build_object(
                       'chapter_id',987654321::bigint,
                       'book_id',987654322::bigint,
                       'version_id',987654323::bigint,
                       'published_at',clock_timestamp(),
                       'first_release',true),
                     ARRAY['chapter_release_fanout_v1'],12,7,clock_timestamp())
             RETURNING id"
        ),
    )
}

async fn request(
    app: &Router,
    id: &str,
    session: Option<&str>,
    csrf_cookie: &str,
    csrf_header: Option<&str>,
    origin: &str,
) -> (StatusCode, String) {
    let mut builder = Request::builder()
        .method("POST")
        .uri(format!("/api/v1/odmen/jobs/{id}/retry"))
        .header(header::ORIGIN, origin);
    if let Some(token) = session {
        builder = builder.header(
            header::COOKIE,
            format!("tor-dev-session={token}; tor-dev-csrf={csrf_cookie}"),
        );
    }
    if let Some(value) = csrf_header {
        builder = builder.header("x-csrf-token", value);
    }
    eprintln!("G07_RETRY_REQUEST_START id={id}");
    let response = tokio::time::timeout(
        std::time::Duration::from_secs(12),
        app.clone().oneshot(builder.body(Body::empty()).unwrap()),
    )
    .await
    .expect("G-07 retry HTTP handler did not complete within 12 seconds")
    .unwrap();
    eprintln!("G07_RETRY_REQUEST_END status={}", response.status());
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 8192).await.unwrap();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

async fn traffic_page(app: &Router, session: Option<&str>) -> axum::response::Response {
    traffic_view(app, session, "/odmen/security/traffic").await
}

async fn traffic_view(app: &Router, session: Option<&str>, path: &str) -> axum::response::Response {
    let mut builder = Request::builder().uri(path);
    if let Some(token) = session {
        builder = builder.header(header::COOKIE, format!("tor-dev-session={token}"));
    }
    app.clone()
        .oneshot(builder.body(Body::empty()).unwrap())
        .await
        .unwrap()
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL /tor_ci"]
async fn g_07_admin_http_retry_is_authorized_fenced_audited_and_idempotent() {
    let url = env::var("TEST_DATABASE_URL").expect("disposable PostgreSQL URL");
    assert!(url.ends_with("/tor_ci"), "never mutate a durable database");
    let catalog = PgCatalog::connect(&url).await.unwrap();
    let pool = catalog.pool().clone();
    let app = tor_web::router_with_postgres_reading_auth(
        catalog,
        PgReader::new(pool.clone()),
        PgAccounts::from_pool(pool.clone()),
        false,
        ORIGIN.to_owned(),
    );

    eprintln!("G07_RETRY_STAGE fixture creation");
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let actor_id: i64 = pg(
        &url,
        &format!(
            "INSERT INTO users(email_normalized,display_name,password_hash)
             VALUES('g-retry-{nonce}@example.invalid','G Retry Admin','$argon2id$ci')
             RETURNING id"
        ),
    )
    .parse()
    .unwrap();
    let session = generate_session_token();
    let csrf = generate_session_token();
    let digest = hex::encode(session_token_digest(&session));
    pg(
        &url,
        &format!(
            "INSERT INTO sessions(token_hash,user_id,expires_at)
             VALUES(decode('{digest}','hex'),{actor_id},clock_timestamp()+interval '1 day')"
        ),
    );
    let event_id = dead_event(&url, &format!("g-admin-retry-{nonce}"));
    pg(
        &url,
        &format!(
            "INSERT INTO event_deliveries(consumer,event_id)
             VALUES('legacy-fanout-v0','{event_id}'::uuid)"
        ),
    );

    eprintln!("G07_RETRY_STAGE identity and outbox fixture created");
    for path in [
        "/odmen/security/traffic?view=vps",
        "/odmen/security/traffic?view=process",
        "/odmen/security/traffic?view=overview",
        "/odmen/security/traffic?view=traffic",
        "/odmen/security/traffic?view=bots",
        "/odmen/security/traffic?view=geography",
        "/odmen/security/traffic?view=diagnostics",
        "/odmen/security/traffic?view=errors",
        "/odmen/security/traffic?view=history",
        "/odmen/security/traffic?view=bans",
    ] {
        assert_eq!(
            traffic_view(&app, Some(&session), path).await.status(),
            StatusCode::FORBIDDEN
        );
    }
    // No session and ordinary members never receive operator rights.
    assert_eq!(
        traffic_page(&app, None).await.status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        traffic_page(&app, Some(&session)).await.status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        request(&app, &event_id, None, &csrf, Some(&csrf), ORIGIN)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        request(&app, &event_id, Some(&session), &csrf, Some(&csrf), ORIGIN)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    pg(
        &url,
        &format!(
            "INSERT INTO account_roles(user_id,role,is_active)
             VALUES({actor_id},'administrator',true)"
        ),
    );
    let traffic = traffic_page(&app, Some(&session)).await;
    assert_eq!(traffic.status(), StatusCode::OK);
    assert_eq!(traffic.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(traffic.headers()["x-robots-tag"], "noindex, nofollow");
    let markup = String::from_utf8(
        to_bytes(traffic.into_body(), 128 * 1024)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap();
    assert!(markup.contains("data-security-view=\"overview\""));
    assert!(markup.contains("Безопасность: активность VPS"));
    assert!(!markup.contains(&session));
    for (path, title) in [
        (
            "/odmen/security/traffic?view=vps",
            "Безопасность: активность VPS",
        ),
        (
            "/odmen/security/traffic?view=process",
            "Счётчики текущего процесса TOR.",
        ),
        ("/odmen/security/traffic?view=traffic", "Трафик VPS"),
        (
            "/odmen/security/traffic?view=bots",
            "Автоматизированный трафик",
        ),
        ("/odmen/security/traffic?view=geography", "География и сети"),
        ("/odmen/security/traffic?view=diagnostics", "Диагностика VPS"),
        ("/odmen/security/traffic?view=errors", "Ошибки страниц"),
        (
            "/odmen/security/traffic?view=history",
            "Безопасность: история VPS",
        ),
        (
            "/odmen/security/traffic?view=bans",
            "Безопасность: блокировки Fail2ban",
        ),
    ] {
        assert_eq!(
            traffic_view(&app, None, path).await.status(),
            StatusCode::UNAUTHORIZED
        );
        let response = traffic_view(&app, Some(&session), path).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(response.headers()["x-robots-tag"], "noindex, nofollow");
        let body = to_bytes(response.into_body(), 128 * 1024).await.unwrap();
        let markup = String::from_utf8_lossy(&body);
        assert!(markup.contains(title));
        assert_eq!(markup.matches("class=\"security-tabs\"").count(), 1);
        assert!(!markup.contains(&session));
    }
    // Credential alone is insufficient: token and same-origin are mandatory.
    assert_eq!(
        request(&app, &event_id, Some(&session), &csrf, None, ORIGIN)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        request(
            &app,
            &event_id,
            Some(&session),
            &csrf,
            Some(&csrf),
            "https://evil.invalid"
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        request(
            &app,
            "not-a-uuid",
            Some(&session),
            &csrf,
            Some(&csrf),
            ORIGIN
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );

    eprintln!("G07_RETRY_STAGE authorized retry");
    let (status, body) = request(&app, &event_id, Some(&session), &csrf, Some(&csrf), ORIGIN).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert!(body.contains("\"status\":\"queued\""));
    assert!(body.contains("\"previous_attempts\":12"));
    assert_eq!(
        pg(
            &url,
            &format!(
                "SELECT (dead_at IS NULL)::text || '/' || attempts::text || '/'
                        || lease_epoch::text
                 FROM outbox_events WHERE id='{event_id}'::uuid"
            ),
        ),
        "true/0/8"
    );
    assert_eq!(
        pg(
            &url,
            &format!("SELECT count(*) FROM event_deliveries WHERE event_id='{event_id}'::uuid"),
        ),
        "1",
        "manual requeue must retain existing consumer acknowledgements"
    );
    assert_eq!(
        request(&app, &event_id, Some(&session), &csrf, Some(&csrf), ORIGIN)
            .await
            .0,
        StatusCode::CONFLICT,
        "a second request must not schedule duplicate work"
    );

    eprintln!("G07_RETRY_STAGE first retry and receipts checked");
    // Two simultaneous operator requests race on the same event row.
    let concurrent = dead_event(&url, &format!("g-admin-concurrent-{nonce}"));
    let (first, second) = tokio::join!(
        request(
            &app,
            &concurrent,
            Some(&session),
            &csrf,
            Some(&csrf),
            ORIGIN
        ),
        request(
            &app,
            &concurrent,
            Some(&session),
            &csrf,
            Some(&csrf),
            ORIGIN
        )
    );
    let statuses = [first.0, second.0];
    assert!(statuses.contains(&StatusCode::ACCEPTED));
    assert!(statuses.contains(&StatusCode::CONFLICT));

    eprintln!("G07_RETRY_STAGE concurrency checked");
    // Unsupported jobs remain dead-lettered, without successful audit rows.
    let unknown = dead_event(&url, &format!("g-admin-unknown-{nonce}"));
    pg(
        &url,
        &format!(
            "UPDATE outbox_events SET event_type='payment.capture' WHERE id='{unknown}'::uuid"
        ),
    );
    assert_eq!(
        request(&app, &unknown, Some(&session), &csrf, Some(&csrf), ORIGIN)
            .await
            .0,
        StatusCode::CONFLICT
    );
    let external = dead_event(&url, &format!("g-admin-external-{nonce}"));
    pg(
        &url,
        &format!(
            "UPDATE outbox_events SET required_consumers=ARRAY['external_mail']::text[]
             WHERE id='{external}'::uuid"
        ),
    );
    assert_eq!(
        request(&app, &external, Some(&session), &csrf, Some(&csrf), ORIGIN)
            .await
            .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        pg(
            &url,
            &format!(
                "SELECT count(*) FROM g_outbox_admin_retry_audit
                 WHERE event_id IN ('{unknown}'::uuid, '{external}'::uuid)"
            ),
        ),
        "0",
        "rejected retries must not generate success audit rows"
    );
    assert_eq!(
        pg(
            &url,
            &format!(
                "SELECT count(*) FROM outbox_events
                 WHERE id IN ('{unknown}'::uuid, '{external}'::uuid)
                   AND dead_at IS NOT NULL AND attempts=12 AND lease_epoch=7"
            ),
        ),
        "2",
        "rejected retries cannot change original event state"
    );
    // A whitelisted event family with a corrupt payload is still unsafe.
    let malformed = dead_event(&url, &format!("g-admin-malformed-{nonce}"));
    pg(
        &url,
        &format!("UPDATE outbox_events SET payload='{{}}'::jsonb WHERE id='{malformed}'::uuid"),
    );
    assert_eq!(
        request(&app, &malformed, Some(&session), &csrf, Some(&csrf), ORIGIN)
            .await
            .0,
        StatusCode::CONFLICT,
        "malformed allowlisted envelopes must not poison real projection workers"
    );
    assert_eq!(
        pg(
            &url,
            &format!(
                "SELECT (dead_at IS NOT NULL)::text FROM outbox_events WHERE id='{malformed}'::uuid"
            ),
        ),
        "true"
    );
    assert_eq!(
        pg(
            &url,
            &format!(
                "SELECT count(*) FROM g_outbox_admin_retry_audit WHERE event_id='{malformed}'::uuid"
            ),
        ),
        "0"
    );
    let child = dead_event(&url, &format!("g-admin-child-{nonce}"));
    pg(
        &url,
        &format!(
            "UPDATE outbox_events SET event_type='reader.chapter.released',
             required_consumers=ARRAY['user_notifications']::text[],
             payload=jsonb_build_object(
               'object_id',987654321::bigint,
               'book_id',987654322::bigint,
               'version_id',987654323::bigint,
               'actor_user_id',987654324::bigint,
               'recipient_user_id',987654325::bigint)
             WHERE id='{child}'::uuid"
        ),
    );
    assert_eq!(
        request(&app, &child, Some(&session), &csrf, Some(&csrf), ORIGIN)
            .await
            .0,
        StatusCode::ACCEPTED,
        "the reviewed in-app notification handler must remain retryable"
    );

    let active = dead_event(&url, &format!("g-admin-active-{nonce}"));
    pg(
        &url,
        &format!(
            "UPDATE outbox_events SET lease_until=clock_timestamp()+interval '5 minutes'
             WHERE id='{active}'::uuid"
        ),
    );
    assert_eq!(
        request(&app, &active, Some(&session), &csrf, Some(&csrf), ORIGIN)
            .await
            .0,
        StatusCode::CONFLICT,
        "a live lease cannot be stolen by an administrator"
    );

    eprintln!("G07_RETRY_STAGE active lease checked");
    let revoked = dead_event(&url, &format!("g-admin-revoked-{nonce}"));
    pg(
        &url,
        &format!(
            "UPDATE account_roles SET is_active=false
             WHERE user_id={actor_id} AND role='administrator'"
        ),
    );
    assert_eq!(
        request(&app, &revoked, Some(&session), &csrf, Some(&csrf), ORIGIN)
            .await
            .0,
        StatusCode::FORBIDDEN,
        "role revocation must be checked on every request"
    );
    assert_eq!(
        traffic_page(&app, Some(&session)).await.status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        pg(
            &url,
            &format!(
                "SELECT (dead_at IS NOT NULL)::text FROM outbox_events WHERE id='{revoked}'::uuid"
            ),
        ),
        "true"
    );

    assert_eq!(
        pg(
            &url,
            &format!(
                "SELECT count(*) FROM g_outbox_admin_retry_audit WHERE event_id='{event_id}'::uuid"
            ),
        ),
        "1",
        "one successful retry must have exactly one append-only audit row"
    );
    eprintln!("G07_RETRY_STAGE done");
    assert_eq!(
        pg(
            &url,
            &format!(
                "SELECT admin_user_id FROM g_outbox_admin_retry_audit
                 WHERE event_id='{event_id}'::uuid"
            ),
        ),
        actor_id.to_string(),
        "every retry must identify its administrator"
    );
    // The append-only trigger rejects both UPDATE and DELETE at PostgreSQL.
    pg_audit_mutation_rejected(
        &url,
        &format!(
            "UPDATE g_outbox_admin_retry_audit SET previous_attempts=0
             WHERE event_id='{event_id}'::uuid"
        ),
    );
    pg_audit_mutation_rejected(
        &url,
        &format!("DELETE FROM g_outbox_admin_retry_audit WHERE event_id='{event_id}'::uuid"),
    );
    // This test shares the disposable /tor_ci database with the later E-08
    // and ChapterPublished tests. Successful administrative retries above use
    // synthetic outbox events with placeholder IDs: they must not be consumed
    // by real projection handlers after this test. Keep the immutable audit
    // and receipts, but return only these three test-created events to dead-letter.
    let fake_ids = format!("'{event_id}'::uuid, '{concurrent}'::uuid, '{child}'::uuid");
    assert_eq!(
        pg(
            &url,
            &format!(
                "WITH quarantined AS (
                   UPDATE outbox_events SET dead_at=clock_timestamp()
                   WHERE id IN ({fake_ids})
                     AND delivered_at IS NULL AND dead_at IS NULL
                   RETURNING id
                 )
                 SELECT count(*) FROM quarantined"
            ),
        ),
        "3",
        "all successfully retried synthetic events must be quarantined"
    );
    assert_eq!(
        pg(
            &url,
            &format!(
                "SELECT count(*) FROM outbox_events
                 WHERE id IN ({fake_ids}) AND dead_at IS NULL"
            ),
        ),
        "0",
        "synthetic retry fixtures cannot leak into later delivery/fanout tests"
    );
    assert_eq!(
        pg(
            &url,
            &format!(
                "SELECT count(*) FROM g_outbox_admin_retry_audit
                 WHERE event_id IN ({fake_ids})"
            ),
        ),
        "3",
        "the three successful retries retain immutable administrator audit records"
    );
    pool.close().await;
}

#[path = "admin_jobs_http_pg/system_mail.rs"]
mod system_mail;
