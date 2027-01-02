//! CORE-002/008: real private Unix socket, actual PostgreSQL and revoked keys.
#![cfg(unix)]
use reqwest::{Client, StatusCode};
use serde_json::{json, Value};
use std::{process::Command, time::Duration};
use tor_books::repositories::PgCatalog;
use tor_ingest::{
    domain::panda_inbox::{credential_digest, Scope},
    repositories::panda_inbox::PgPandaInbox,
    services::panda_inbox::{EnvelopeKey, PandaInbox},
};

#[path = "panda_inbox_http_pg/admin_web.rs"]
mod admin_web;

const BOT: i64 = 77999101;

#[track_caller]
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
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr);
        let reason = if detail.contains("lock timeout") {
            "lock timeout"
        } else if detail.contains("foreign key") {
            "foreign key"
        } else if detail.contains("duplicate key") {
            "duplicate key"
        } else if detail.contains("permission denied") {
            "permissions"
        } else {
            "other"
        };
        panic!("fixture SQL failed ({reason}), exit {}", output.status);
    }
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

async fn post(client: &Client, method: &str, key: &str, body: Value) -> (StatusCode, Value) {
    let response = client
        .post(format!("http://localhost/internal/panda/v1/inbox/{method}"))
        .bearer_auth(key)
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = response.status();
    let value = if status == StatusCode::OK {
        response.json().await.unwrap()
    } else {
        Value::Null
    };
    (status, value)
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL /tor_ci"]
async fn scoped_inbox_http_persists_ciphertext_and_fences_revocation() {
    exercise_inbox(BOT, "admin").await;
    exercise_inbox(BOT + 1, "promo").await;
}

async fn exercise_inbox(bot: i64, profile: &str) {
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    let key = "a".repeat(43);
    let replacement = "b".repeat(43);
    let digest = hex::encode(credential_digest(&key).unwrap());
    pg(
        &url,
        &format!(
            "INSERT INTO public.panda_poll_streams(bot_id,profile,stage,enabled)
         VALUES({bot},'{profile}','test',true);
         INSERT INTO public.panda_service_principals(bot_id,credential_sha256,enabled)
         VALUES({bot},decode('{digest}','hex'),true);"
        ),
    );
    let catalog = PgCatalog::connect(&url).await.unwrap();
    let service = PandaInbox::new(
        PgPandaInbox::new(catalog.pool().clone()),
        EnvelopeKey::new([7; 32]).unwrap(),
    );
    let path = std::env::temp_dir().join(format!("tor-panda-{}-{bot}.sock", std::process::id()));
    let listener = tokio::net::UnixListener::bind(&path).unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, tor_web::panda_inbox_http::private_router(service))
            .await
            .unwrap();
    });
    let client = Client::builder()
        .unix_socket(path.as_path())
        .timeout(Duration::from_secs(10))
        .no_proxy()
        .build()
        .unwrap();
    let claim = json!({"bot_id": bot, "profile": profile, "stage": "test"});
    let foreign_profile = if profile == "promo" { "admin" } else { "promo" };
    let foreign = json!({"bot_id": bot, "profile": foreign_profile, "stage": "test"});
    assert_eq!(
        post(&client, "claim", &replacement, claim.clone()).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        post(&client, "claim", &key, foreign).await.0,
        StatusCode::UNAUTHORIZED
    );
    let (status, first) = post(&client, "claim", &key, claim.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(first["offset"], 0);
    assert_eq!(
        post(&client, "claim", &key, claim.clone()).await.0,
        StatusCode::CONFLICT
    );
    let mut commit = claim.clone();
    commit["generation"] = first["generation"].clone();
    commit["offset"] = json!(0);
    commit["updates"] = json!([
        {"update_id": 9, "message": {"text": "private fixture"}},
        {"update_id": 8, "message": {}}
    ]);
    assert_eq!(
        post(&client, "commit", &key, commit.clone()).await.0,
        StatusCode::BAD_REQUEST
    );
    let poll = json!({
        "update_id": 9,
        "poll": {
            "id": "fixture-poll",
            "question": "Book?",
            "options": [
                {"text": "One", "voter_count": 2},
                {"text": "Two", "voter_count": 3}
            ],
            "total_voter_count": 5,
            "is_closed": true,
            "is_anonymous": true,
            "type": "regular",
            "allows_multiple_answers": false
        }
    });
    commit["updates"] = json!([
        {"update_id": 8, "message": {"text": "private fixture"}},
        poll.clone()
    ]);
    let (status, receipt) = post(&client, "commit", &key, commit.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(receipt["offset"], 10);
    assert_eq!(
        post(&client, "commit", &key, commit).await.0,
        StatusCode::CONFLICT
    );
    let encrypted = hex::decode(pg(
        &url,
        &format!(
        "SELECT encode(envelope,'hex') FROM public.panda_inbox WHERE bot_id={bot} AND update_id=8"
    ),
    ))
    .unwrap();
    assert!(encrypted.starts_with(b"PDI1"));
    assert!(!encrypted
        .windows(15)
        .any(|bytes| bytes == b"private fixture"));
    let plaintext = EnvelopeKey::new([7; 32])
        .unwrap()
        .open(Scope::new(bot, profile, "test").unwrap(), 8, &encrypted)
        .unwrap();
    let event: Value = serde_json::from_slice(&plaintext).unwrap();
    assert_eq!(event["message"]["text"], "private fixture");
    let poll_envelope = hex::decode(pg(
        &url,
        &format!(
            "SELECT encode(envelope,'hex') FROM public.panda_inbox WHERE bot_id={bot} AND update_id=9"
        ),
    ))
    .unwrap();
    assert!(poll_envelope.starts_with(b"PDI1"));
    assert!(!poll_envelope
        .windows(b"fixture-poll".len())
        .any(|bytes| bytes == b"fixture-poll"));
    let plaintext = EnvelopeKey::new([7; 32])
        .unwrap()
        .open(Scope::new(bot, profile, "test").unwrap(), 9, &poll_envelope)
        .unwrap();
    let event: Value = serde_json::from_slice(&plaintext).unwrap();
    if profile == "promo" {
        assert_eq!(event, poll);
    } else {
        assert_eq!(event, json!({"update_id": 9, "panda_unhandled": true}));
    }
    let digest = hex::encode(credential_digest(&replacement).unwrap());
    pg(
        &url,
        &format!(
            "UPDATE public.panda_service_principals SET credential_sha256=decode('{digest}','hex'),
         changed_at=clock_timestamp() WHERE bot_id={bot}"
        ),
    );
    assert_eq!(
        post(&client, "claim", &key, claim.clone()).await.0,
        StatusCode::UNAUTHORIZED
    );
    let (status, restarted) = post(&client, "claim", &replacement, claim.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(restarted["offset"], 10);
    pg(
        &url,
        &format!("UPDATE public.panda_service_principals SET enabled=false WHERE bot_id={bot}"),
    );
    let mut empty = claim.clone();
    empty["generation"] = restarted["generation"].clone();
    empty["offset"] = json!(10);
    empty["updates"] = json!([]);
    assert_eq!(
        post(&client, "commit", &replacement, empty).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        pg(
            &url,
            &format!("SELECT count(*) FROM public.panda_inbox WHERE bot_id={bot}")
        ),
        "2"
    );
    server.abort();
    let _ = server.await;
    std::fs::remove_file(path).unwrap();
    pg(
        &url,
        &format!(
            "DELETE FROM public.panda_inbox WHERE bot_id={bot};
         DELETE FROM public.panda_service_principals WHERE bot_id={bot};
         DELETE FROM public.panda_poll_streams WHERE bot_id={bot};"
        ),
    );
}

async fn delivery_post(
    client: &Client,
    method: &str,
    key: &str,
    body: Value,
) -> (StatusCode, Value) {
    let response = client
        .post(format!(
            "http://localhost/internal/panda/v1/delivery/{method}"
        ))
        .bearer_auth(key)
        .json(&body)
        .send()
        .await
        .unwrap();
    let status = response.status();
    let value = if status == StatusCode::OK {
        response.json().await.unwrap()
    } else {
        Value::Null
    };
    (status, value)
}

#[tokio::test]
#[ignore = "requires disposable TEST_DATABASE_URL /tor_ci"]
async fn scoped_admin_delivery_http_checks_grant_and_exact_receipts() {
    let bot = BOT + 2;
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    let key = "c".repeat(43);
    let digest = hex::encode(credential_digest(&key).unwrap());
    pg(
        &url,
        &format!(
            "INSERT INTO public.panda_poll_streams(bot_id,profile,stage,enabled)
         VALUES({bot},'admin','test',true);
         INSERT INTO public.panda_service_principals(bot_id,credential_sha256,enabled)
         VALUES({bot},decode('{digest}','hex'),true);"
        ),
    );
    let user = pg(
        &url,
        "INSERT INTO public.users(email_normalized,display_name,password_hash)
        VALUES('panda-http-delivery@example.invalid','Delivery fixture','$argon2id$fixture')
        RETURNING id",
    );
    let binding = pg(&url, &format!(
        "INSERT INTO public.account_roles(user_id,role,is_active) VALUES({user},'administrator',true);
         INSERT INTO public.panda_identity_bindings(stage,user_id,telegram_user_id)
         VALUES('test',{user},4102) RETURNING id"
    ));
    pg(&url, &format!(
        "INSERT INTO public.panda_bot_contacts(binding_id,bot_id,stage,telegram_user_id,chat_id,status)
         VALUES({binding},{bot},'test',4102,4102,'available');
         INSERT INTO public.panda_notification_channels(binding_id,bot_id) VALUES({binding},{bot});
         INSERT INTO public.panda_notification_preferences(binding_id,bot_id,category,mode)
         VALUES({binding},{bot},'admin_test','immediate');"
    ));
    let event = pg(&url, &format!(
        "INSERT INTO public.outbox_events(event_type,schema_version,aggregate_kind,aggregate_id,dedupe_key,payload,required_consumers)
         VALUES('PandaAdminTestNotification',1,'user',{user},'panda-http-delivery-test','{{}}',ARRAY['fixture']) RETURNING id"
    ));
    pg(&url, &format!(
        "SELECT public.panda_stage_delivery({bot},'{event}','admin_test',{user},{binding},0::smallint,
         clock_timestamp(),clock_timestamp()+interval '10 minutes')"
    ));
    let catalog = PgCatalog::connect(&url).await.unwrap();
    let service = PandaInbox::new(
        PgPandaInbox::new(catalog.pool().clone()),
        EnvelopeKey::new([7; 32]).unwrap(),
    );
    let path = std::env::temp_dir().join(format!("tor-panda-{}-{bot}.sock", std::process::id()));
    let listener = tokio::net::UnixListener::bind(&path).unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, tor_web::panda_inbox_http::private_router(service))
            .await
            .unwrap();
    });
    let client = Client::builder()
        .unix_socket(path.as_path())
        .timeout(Duration::from_secs(10))
        .no_proxy()
        .build()
        .unwrap();
    let scope = json!({"bot_id": bot, "profile": "admin", "stage": "test"});
    assert_eq!(
        delivery_post(&client, "claim", &"d".repeat(43), scope.clone())
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    let mut foreign = scope.clone();
    foreign["stage"] = json!("production");
    assert_eq!(
        delivery_post(&client, "claim", &key, foreign).await.0,
        StatusCode::UNAUTHORIZED
    );
    let (status, claim) = delivery_post(&client, "claim", &key, scope.clone()).await;
    assert_eq!(status, StatusCode::OK);
    let mut begin = scope.clone();
    begin["lease"] = claim["lease"].clone();
    assert_eq!(
        delivery_post(&client, "begin", &key, begin.clone()).await.0,
        StatusCode::CONFLICT
    );
    pg(
        &url,
        &format!(
            "UPDATE public.panda_notification_channels SET paused=false WHERE binding_id={binding}"
        ),
    );
    let mut injected = begin.clone();
    injected["text"] = json!("not authorized");
    assert_eq!(
        delivery_post(&client, "begin", &key, injected).await.0,
        StatusCode::BAD_REQUEST
    );
    let (status, grant) = delivery_post(&client, "begin", &key, begin.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(grant["destination"], 4102);
    assert!(grant["text"]
        .as_str()
        .is_some_and(|s| s.contains("Panda Admin")));
    assert_eq!(
        delivery_post(&client, "begin", &key, begin.clone()).await.0,
        StatusCode::CONFLICT
    );
    // Evidence remains recordable after opt-out. It cannot grant another send.
    pg(
        &url,
        &format!(
            "UPDATE public.panda_notification_channels SET paused=true WHERE binding_id={binding}"
        ),
    );
    let mut record = begin;
    record["attempt"] = grant["attempt"].clone();
    record["outcome"] = json!({"kind": "moved", "destination": -4201});
    let (status, receipt) = delivery_post(&client, "record", &key, record.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(receipt["outcome"], record["outcome"]);
    assert_eq!(receipt["recorded"], true);
    assert_eq!(
        delivery_post(&client, "record", &key, record.clone())
            .await
            .0,
        StatusCode::OK
    );
    let mut wrong = record.clone();
    wrong["lease"]["binding_revision"] = json!(binding.parse::<i64>().unwrap() + 1);
    assert_eq!(
        delivery_post(&client, "record", &key, wrong).await.0,
        StatusCode::CONFLICT
    );
    record["outcome"]["destination"] = json!(-4202);
    assert_eq!(
        delivery_post(&client, "record", &key, record).await.0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        pg(
            &url,
            &format!(
                "SELECT count(*) FROM public.panda_delivery_attempts a
            JOIN public.panda_delivery_intents i ON i.id=a.intent_id
            WHERE i.bot_id={bot} AND i.status='moved' AND octet_length(a.moved_target_tag)=32"
            )
        ),
        "1"
    );
    assert_eq!(
        pg(&url, &format!("SELECT chat_id FROM public.panda_bot_contacts WHERE binding_id={binding} AND bot_id={bot}")),
        "4102"
    );
    let (status, empty) = delivery_post(&client, "claim", &key, scope.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert!(empty["lease"].is_null());
    pg(
        &url,
        &format!("UPDATE public.panda_service_principals SET enabled=false WHERE bot_id={bot}"),
    );
    assert_eq!(
        delivery_post(&client, "claim", &key, scope).await.0,
        StatusCode::UNAUTHORIZED
    );
    server.abort();
    let _ = server.await;
    std::fs::remove_file(path).unwrap();
    pg(
        &url,
        &format!(
            "DELETE FROM public.panda_delivery_attempts a USING public.panda_delivery_intents i
         WHERE a.intent_id=i.id AND i.bot_id={bot};
         DELETE FROM public.panda_delivery_intents WHERE bot_id={bot};
         DELETE FROM public.outbox_events WHERE id='{event}';
         DELETE FROM public.panda_identity_bindings WHERE id={binding};
         DELETE FROM public.panda_service_principals WHERE bot_id={bot};
         DELETE FROM public.panda_poll_streams WHERE bot_id={bot};
         DELETE FROM public.account_roles WHERE user_id={user};
         DELETE FROM public.users WHERE id={user};"
        ),
    );
}
