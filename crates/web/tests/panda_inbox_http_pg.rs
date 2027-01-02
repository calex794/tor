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

const BOT: i64 = 77999101;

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
    assert!(output.status.success(), "fixture SQL failed");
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
