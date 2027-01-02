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

#[tokio::test]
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
    let binding: i64 = pg(
        &url,
        &format!(
            "INSERT INTO panda_identity_bindings(stage,user_id,telegram_user_id)
             VALUES('test',{actor},{CHAT}) RETURNING id"
        ),
    )
    .parse()
    .unwrap();
    pg(
        &url,
        &format!(
            "INSERT INTO panda_bot_contacts(binding_id,bot_id,stage,telegram_user_id,chat_id,status)
             VALUES({binding},{BOT},'test',{CHAT},{CHAT},'available')"
        ),
    );

    let catalog = PgCatalog::connect(&url).await.unwrap();
    let pool = catalog.pool().clone();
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
    let (status, html) = request(&app, Some(&token), &csrf, ORIGIN, None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("Разрешить тестовые уведомления"));
    assert!(!html.contains("Поставить тестовое сообщение в очередь"));
    assert!(!html.contains(&token));
    let (status, foreign) = request(&app, Some(&other_token), &csrf, ORIGIN, None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(foreign.contains("Нет подтверждённой привязки"));
    assert!(!foreign.contains("name=\"action\""));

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
             DELETE FROM outbox_events WHERE id IN
                (SELECT event_id FROM panda_delivery_intents WHERE bot_id={BOT});
             DELETE FROM panda_delivery_intents WHERE bot_id={BOT};
             DELETE FROM panda_identity_bindings WHERE id={binding};
             DELETE FROM panda_poll_streams WHERE bot_id={BOT};
             DELETE FROM sessions WHERE user_id IN ({actor},{other});
             DELETE FROM account_roles WHERE user_id IN ({actor},{other});
             DELETE FROM users WHERE id IN ({actor},{other});"
        ),
    );
}
