//! Exercise the real collector with a synthetic, preauthorized issuer.
use super::*;
use sha2::{Digest, Sha256};
use tor_recommendations::domain::flow_engine::{
    reading_session::{grant::Scope, transport::SignedFrame, ReadingFrame},
    witness::{Key, Keyring},
};

async fn send(app: &Router, cookie: &str, packet: SignedFrame) -> Response {
    send_bytes(app, cookie, &packet.encode()).await
}

async fn send_bytes(app: &Router, cookie: &str, bytes: &[u8]) -> Response {
    app.clone()
        .oneshot(
            Request::post(API)
                .header(header::ORIGIN, ORIGIN)
                .header(header::COOKIE, cookie)
                .header(header::CONTENT_TYPE, "application/octet-stream")
                .header("x-tor-observation", "1")
                .body(Body::from(bytes.to_vec()))
                .unwrap(),
        )
        .await
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn reading_v3_only_acknowledges_authorized_commits() {
    let f = Fixture::new().await;
    let owner = std::env::var("MIGRATOR_URL").unwrap();
    assert!(
        owner.starts_with("postgresql://tor_migrator:")
            && owner.contains(&format!(
                "@127.0.0.1:{}/",
                std::env::var("FLOW_TEST_PG_PORT").unwrap_or_else(|_| "5432".into())
            ))
            && owner.ends_with("/tor_ci")
    );
    let epoch: u64 = sql(
        &f.url,
        "SELECT max(epoch) FROM flow_observation_epochs WHERE NOT retired",
    )
    .parse()
    .unwrap();
    let now: u64 = sql(
        &f.url,
        "SELECT floor(extract(epoch FROM clock_timestamp()))::bigint",
    )
    .parse()
    .unwrap();
    let keys = Keyring::new(Key::new(1, [5; 32]).unwrap(), None).unwrap();
    let scope = Scope {
        session_id: u64::try_from(f.actor).unwrap(),
        edition_id: 7,
        epoch,
        binding: session_token_digest(f.cookie.strip_prefix("tor-dev-session=").unwrap()),
        session_started_at: now - 120,
    };
    let (tag, grant) = keys
        .reading_grants()
        .unwrap()
        .issue(scope, now - 90)
        .unwrap();
    let app = f
        .runtime
        .clone()
        .with_compact_engine(keys)
        .attach_routes(Router::new());
    let slot = now / 30 - 1;
    let window = slot / 30 * 30;
    let bit = 1 << (slot - window);
    let packet = SignedFrame {
        tag,
        frame: ReadingFrame::new(window, bit, bit, 3).unwrap(),
    };
    // A valid signed tag plus login cannot create a session or authorize itself.
    private(&send(&app, &f.cookie, packet).await, StatusCode::FORBIDDEN);
    let sid = scope.session_id;
    let digest = hex::encode(Sha256::digest(tag));
    let issued = grant.record().issued_at;
    let expires = grant.expires_at();
    let started = scope.session_started_at;
    sql(
        &owner,
        &format!(
            "BEGIN;
         INSERT INTO flow_reading_sessions(sid,epoch,started_at,last_seen)
            VALUES({sid},{epoch},{started},{started});
         INSERT INTO flow_reading_grants(digest,sid,ordinal,edition,key_id,issued_at,expires_at)
            VALUES(decode('{digest}','hex'),{sid},1,7,1,{issued},{expires});
         COMMIT"
        ),
    );
    private(&send(&app, "", packet).await, StatusCode::FORBIDDEN);
    private(
        &send(
            &app,
            &f.cookie,
            SignedFrame {
                tag: [0; 32],
                ..packet
            },
        )
        .await,
        StatusCode::FORBIDDEN,
    );
    let state = format!(
        "SELECT (SELECT count(*) FROM flow_reading_time WHERE sid={sid})||'|'||
         (SELECT coalesce(sum(segments),0) FROM flow_reading_editions WHERE sid={sid})||'|'||
         (SELECT coalesce(sum(octet_length(frames)),0) FROM flow_reading_receipts WHERE digest=decode('{digest}','hex'))");
    assert_eq!(sql(&f.url, &state), "0|0|0");
    for _ in 0..2 {
        private(&send(&app, &f.cookie, packet).await, StatusCode::NO_CONTENT);
        assert_eq!(sql(&f.url, &state), "1|3|19");
    }
    // A bad second envelope must not commit an otherwise valid first one.
    let next = SignedFrame {
        frame: ReadingFrame::new(window, bit, bit, 7).unwrap(),
        ..packet
    };
    let last = SignedFrame {
        frame: ReadingFrame::new(window, bit, bit, 15).unwrap(),
        ..packet
    };
    let forged = SignedFrame {
        tag: [0; 32],
        ..last
    };
    let mut batch = next.encode().to_vec();
    batch.extend_from_slice(&forged.encode());
    private(
        &send_bytes(&app, &f.cookie, &batch).await,
        StatusCode::FORBIDDEN,
    );
    assert_eq!(sql(&f.url, &state), "1|3|19");
    batch[52] = 2;
    private(
        &send_bytes(&app, &f.cookie, &batch).await,
        StatusCode::BAD_REQUEST,
    );
    assert_eq!(sql(&f.url, &state), "1|3|19");
    let mut batch = next.encode().to_vec();
    batch.extend_from_slice(&last.encode());
    for _ in 0..2 {
        private(
            &send_bytes(&app, &f.cookie, &batch).await,
            StatusCode::NO_CONTENT,
        );
        assert_eq!(sql(&f.url, &state), "1|15|57");
    }
    sql(
        &owner,
        &format!(
            "BEGIN;
         SELECT sid FROM flow_reading_sessions WHERE sid={sid} FOR UPDATE;
         DELETE FROM flow_reading_grants WHERE digest=decode('{digest}','hex');
         COMMIT"
        ),
    );
    private(&send(&app, &f.cookie, packet).await, StatusCode::FORBIDDEN);
    assert_eq!(sql(&f.url, &state), "1|15|0");
    sql(
        &owner,
        &format!("DELETE FROM flow_reading_sessions WHERE sid={sid}"),
    );
    f.cleanup().await;
    println!("FLOW_READING_HTTP_OK login=true durable_ack=true replay=true revoked=true batch_atomic=true");
}

#[path = "issuer.rs"]
mod issuer;
