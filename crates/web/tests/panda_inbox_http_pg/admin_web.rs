//! Real browser form HTTP contract against the disposable PostgreSQL fixture.
use super::pg;
use axum::{
    body::{to_bytes, Body},
    http::{header, Request, StatusCode},
    Router,
};
use tor_accounts::{
    repositories::PgAccounts,
    services::security::{generate_session_token, session_token_digest},
};
use tor_books::repositories::PgCatalog;
use tor_reading::repositories::PgReader;
use tower::ServiceExt;

#[path = "../support/enot_visual_capture.rs"]
mod enot_visual_capture;

const ORIGIN: &str = "http://127.0.0.1:3098";
const PAGE: &str = "/odmen/telegram/admin-test";
const BOT: i64 = 10531;
const CHAT: i64 = 5301;
const REQUEST_ID: &str = "5dc9cf1d-9199-4bf1-9c9b-e6b2617a3d92";

async fn request(
    app: &Router,
    token: Option<&str>,
    csrf: &str,
    origin: &str,
    payload: Option<String>,
) -> (StatusCode, String) {
    let mut builder = Request::builder().uri(PAGE).header(header::ORIGIN, origin);
    if let Some(token) = token {
        builder = builder.header(
            header::COOKIE,
            format!("tor-dev-session={token}; tor-dev-csrf={csrf}"),
        );
    }
    let body = if let Some(payload) = payload {
        builder = builder
            .method("POST")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded");
        Body::from(payload)
    } else {
        Body::empty()
    };
    let response = app
        .clone()
        .oneshot(builder.body(body).unwrap())
        .await
        .unwrap();
    let status = response.status();
    if status == StatusCode::OK {
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(response.headers()["x-robots-tag"], "noindex, nofollow");
    }
    let bytes = to_bytes(response.into_body(), 128 * 1024).await.unwrap();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

fn form(binding: i64, revision: i64, csrf: &str, action: &str) -> String {
    format!(
        "binding={binding}&channel={revision}&category={revision}&csrf_token={csrf}&request={REQUEST_ID}&action={action}"
    )
}

fn fixture_user(url: &str, name: &str, token: &str) -> i64 {
    let digest = hex::encode(session_token_digest(token));
    let actor: i64 = pg(
        url,
        &format!(
            "INSERT INTO users(email_normalized,display_name,password_hash)
             VALUES('panda-admin-web-{name}@example.invalid','Panda fixture','$argon2id$fixture')
             RETURNING id"
        ),
    )
    .parse()
    .unwrap();
    pg(
        url,
        &format!(
            "INSERT INTO sessions(token_hash,user_id,expires_at)
             VALUES(decode('{digest}','hex'),{actor},clock_timestamp()+interval '1 hour')"
        ),
    );
    actor
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable tor_ci and explicit fixture-only test web settings"]
async fn admin_test_web_checks_owner_csrf_revision_and_queue_state() {
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    assert!(url.ends_with("/tor_ci") && url.contains("127.0.0.1"));
    assert_eq!(
        std::env::var("TOR_PANDA_ADMIN_TEST_WEB_ENABLED").as_deref(),
        Ok("1")
    );
    assert_eq!(
        std::env::var("TOR_PANDA_ADMIN_TEST_WEB_BOT_ID").as_deref(),
        Ok("10531")
    );
    assert_eq!(
        std::env::var("TOR_PANDA_ADMIN_TEST_WEB_CHAT_ID").as_deref(),
        Ok("5301")
    );
    let token = generate_session_token();
    let other_token = generate_session_token();
    let csrf = generate_session_token();
    let actor = fixture_user(&url, "actor", &token);
    let other = fixture_user(&url, "other", &other_token);
    pg(
        &url,
        &format!(
            "INSERT INTO panda_poll_streams(bot_id,profile,stage,enabled)
             VALUES({BOT},'admin','test',true)"
        ),
    );
    let catalog = PgCatalog::connect(&url).await.unwrap();
    let pool = catalog.pool().clone();
    let inbox = super::PandaInbox::new(
        super::PgPandaInbox::new(pool.clone()),
        super::EnvelopeKey::new([7; 32]).unwrap(),
    );
    let app = tor_web::router_with_postgres_reading_auth(
        catalog,
        PgReader::new(pool.clone()),
        PgAccounts::from_pool(pool),
        false,
        ORIGIN.to_owned(),
    );

    assert_eq!(
        request(&app, None, &csrf, ORIGIN, None).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        request(&app, Some(&token), &csrf, ORIGIN, None).await.0,
        StatusCode::FORBIDDEN
    );
    pg(
        &url,
        &format!(
            "INSERT INTO account_roles(user_id,role,is_active)
             VALUES({actor},'administrator',true),({other},'administrator',true)"
        ),
    );
    let binding = enroll(&app, &url, &inbox, &token, &other_token, &csrf, actor).await;
    let (status, html) = request(&app, Some(&token), &csrf, ORIGIN, None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("Разрешить тестовые уведомления"));
    assert!(!html.contains("Поставить тестовое сообщение в очередь"));
    assert!(!html.contains(&token));
    let (status, foreign) = request(&app, Some(&other_token), &csrf, ORIGIN, None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(foreign.contains("Нет подтверждённой привязки"));
    assert!(!foreign.contains("name=\"binding\""));
    assert!(!foreign.contains("value=\"enable\""));
    assert!(!foreign.contains("value=\"enqueue\""));

    let enable = form(binding, 0, &csrf, "enable");
    assert_eq!(
        request(
            &app,
            Some(&other_token),
            &csrf,
            ORIGIN,
            Some(enable.clone())
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        request(
            &app,
            Some(&token),
            &csrf,
            "https://foreign.invalid",
            Some(enable.clone())
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        request(
            &app,
            Some(&token),
            &csrf,
            ORIGIN,
            Some(form(binding, 0, "wrong", "enable"))
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        request(
            &app,
            Some(&token),
            &csrf,
            ORIGIN,
            Some(form(binding, 0, &csrf, "enqueue"))
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        request(&app, Some(&token), &csrf, ORIGIN, Some(enable.clone()))
            .await
            .0,
        StatusCode::SEE_OTHER
    );
    assert_eq!(
        request(&app, Some(&token), &csrf, ORIGIN, Some(enable))
            .await
            .0,
        StatusCode::CONFLICT
    );
    let (_, html) = request(&app, Some(&token), &csrf, ORIGIN, None).await;
    assert!(html.contains("Поставить тестовое сообщение в очередь"));
    let enqueue = form(binding, 1, &csrf, "enqueue");
    for _ in 0..2 {
        assert_eq!(
            request(&app, Some(&token), &csrf, ORIGIN, Some(enqueue.clone()))
                .await
                .0,
            StatusCode::SEE_OTHER
        );
    }
    let (_, html) = request(&app, Some(&token), &csrf, ORIGIN, None).await;
    assert!(html.contains("Ожидает отправки"));
    capture_admin_test(&app, &token, &csrf).await;
    assert_eq!(
        pg(
            &url,
            &format!("SELECT count(*) FROM panda_delivery_intents WHERE bot_id={BOT}")
        ),
        "1"
    );
    assert_eq!(
        request(
            &app,
            Some(&token),
            &csrf,
            ORIGIN,
            Some(form(binding, 1, &csrf, "pause"))
        )
        .await
        .0,
        StatusCode::SEE_OTHER
    );
    let (_, html) = request(&app, Some(&token), &csrf, ORIGIN, None).await;
    assert!(html.contains("Задание отменено"));
    assert!(!html.contains("Поставить тестовое сообщение в очередь"));
    assert_eq!(
        request(&app, Some(&token), &csrf, ORIGIN, Some(enqueue))
            .await
            .0,
        StatusCode::CONFLICT
    );
    pg(
        &url,
        &format!("UPDATE account_roles SET is_active=false WHERE user_id={actor}"),
    );
    assert_eq!(
        request(&app, Some(&token), &csrf, ORIGIN, None).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        request(
            &app,
            Some(&token),
            &csrf,
            ORIGIN,
            Some(form(binding, 2, &csrf, "enable"))
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    pg(
        &url,
        &format!(
            "DELETE FROM event_deliveries WHERE event_id IN
                (SELECT event_id FROM panda_delivery_intents WHERE bot_id={BOT});
             WITH removed AS (
                 DELETE FROM panda_delivery_intents WHERE bot_id={BOT} RETURNING event_id
             )
             DELETE FROM outbox_events WHERE id IN (SELECT event_id FROM removed);
             DELETE FROM panda_link_challenges WHERE bot_id={BOT};
             DELETE FROM panda_service_principals WHERE bot_id={BOT};
             DELETE FROM panda_identity_bindings WHERE id={binding};
             DELETE FROM panda_poll_streams WHERE bot_id={BOT};
             DELETE FROM sessions WHERE user_id IN ({actor},{other});
             DELETE FROM account_roles WHERE user_id IN ({actor},{other});
             DELETE FROM users WHERE id IN ({actor},{other});"
        ),
    );
}

// Reuse the current disposable PG router and authenticated fixture session.
// No network access outside the loopback browser fixture, no real Telegram.
async fn capture_admin_test(app: &Router, token: &str, csrf: &str) {
    if !enot_visual_capture::enabled() {
        return;
    }
    let listener = tokio::net::TcpListener::bind("127.0.0.1:3098")
        .await
        .expect("disposable browser fixture listener");
    let router = app.clone();
    let server = tokio::spawn(async move {
        axum::serve(listener, router)
            .await
            .expect("disposable browser fixture server");
    });
    let cookie = format!("tor-dev-session={token}; tor-dev-csrf={csrf}");
    let captured = enot_visual_capture::capture_existing(&cookie, &[(PAGE, PAGE)]).await;
    server.abort();
    let _ = server.await;
    assert!(captured);
}

async fn enroll(
    app: &Router,
    url: &str,
    inbox: &super::PandaInbox,
    token: &str,
    other: &str,
    csrf: &str,
    actor: i64,
) -> i64 {
    use serde_json::json;
    use tor_accounts::services::security::hash_password;
    use tor_ingest::domain::panda_admin_test::Target;

    let password = "DisposablePandaLinkFixture2027";
    let hash = hash_password(password).unwrap();
    let principal = super::credential_digest(&"z".repeat(43)).unwrap();
    let encoded = hex::encode(principal);
    pg(
        url,
        &format!(
            "UPDATE users SET password_hash='{hash}' WHERE id={actor};
             INSERT INTO panda_service_principals(bot_id,credential_sha256,enabled)
             VALUES({BOT},decode('{encoded}','hex'),true)"
        ),
    );
    let issue = format!("csrf_token={csrf}&action=link_issue");
    let (status, html) = request(app, Some(token), csrf, ORIGIN, Some(issue)).await;
    assert_eq!(status, StatusCode::OK);
    let secret = html.split_once("/start panda_link_").unwrap().1;
    let secret = secret.split_once("</pre>").unwrap().0;
    assert_eq!(secret.len(), 43);
    let id = html.split_once("name=\"challenge\" value=\"").unwrap().1;
    let id = id.split_once('"').unwrap().0;
    let review = format!("csrf_token={csrf}&action=link_review&challenge={id}");
    let early = request(app, Some(token), csrf, ORIGIN, Some(review.clone())).await;
    assert_eq!(early.0, StatusCode::CONFLICT);
    let scope = super::Scope::new(BOT, "admin", "test").unwrap();
    let mut batch = json!({"bot_id": BOT, "profile": "admin", "stage": "test"});
    let cursor = inbox.claim(&principal, scope, &batch).await.unwrap();
    let date: i64 = pg(url, "SELECT floor(extract(epoch FROM now()))::bigint")
        .parse()
        .unwrap();
    let event = |id: i64, text: String| {
        json!({"update_id": id, "message": {
            "message_id": id, "date": date, "text": text,
            "chat": {"id": CHAT, "type": "private"},
            "from": {"id": CHAT, "is_bot": false}
        }})
    };
    batch["generation"] = json!(cursor.generation);
    batch["offset"] = json!(cursor.offset);
    batch["updates"] = json!([
        event(1, format!("/start panda_link_{secret}")),
        event(2, format!("/confirm_link {secret}"))
    ]);
    inbox.commit(&principal, scope, &batch).await.unwrap();
    let target = Target::new(BOT, CHAT).unwrap();
    inbox.scan_admin_links(target, -1, 16).await.unwrap();
    let foreign = request(app, Some(other), csrf, ORIGIN, Some(review.clone())).await;
    assert_eq!(foreign.0, StatusCode::CONFLICT);
    let (status, html) = request(app, Some(token), csrf, ORIGIN, Some(review)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(!html.contains(secret));
    assert!(html.contains(&format!("Telegram ID {CHAT}")));
    let confirm = format!("csrf_token={csrf}&action=link_confirm&challenge={id}&candidate={CHAT}");
    let wrong = format!("{confirm}&password=incorrect");
    let rejected = request(app, Some(token), csrf, ORIGIN, Some(wrong)).await;
    assert_eq!(rejected.0, StatusCode::FORBIDDEN);
    let valid = format!("{confirm}&password={password}");
    let saved = request(app, Some(token), csrf, ORIGIN, Some(valid.clone())).await;
    assert_eq!(saved.0, StatusCode::SEE_OTHER);
    let replay = request(app, Some(token), csrf, ORIGIN, Some(valid)).await;
    assert_eq!(replay.0, StatusCode::CONFLICT);
    pg(
        url,
        &format!(
            "SELECT id FROM panda_identity_bindings
             WHERE stage='test' AND user_id={actor} AND telegram_user_id={CHAT}"
        ),
    )
    .parse()
    .unwrap()
}
