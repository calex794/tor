//! Durable issuer lookup and signed admission acceptance.
use super::*;

type IssuerRow = (i64, i64, Vec<u8>, i64, i64, i64, i64);

/// A disposable trusted issuer table. The ingestion role can look up an
/// opaque grant but cannot create or change its metadata.
async fn install_grants(owner: &mut PgConnection) {
    for statement in [
        "CREATE TABLE rs_grant (
           tag bytea PRIMARY KEY CHECK(octet_length(tag)=32),
           sid bigint NOT NULL REFERENCES rs_session(sid) ON DELETE CASCADE,
           edition bigint NOT NULL CHECK(edition>0),
           epoch bigint NOT NULL CHECK(epoch>0),
           binding bytea NOT NULL CHECK(octet_length(binding)=32),
           started_at bigint NOT NULL CHECK(started_at>=0),
           key_id bigint NOT NULL CHECK(key_id BETWEEN 1 AND 4294967295),
           issued_at bigint NOT NULL CHECK(issued_at>=started_at),
           expires_at bigint NOT NULL CHECK(expires_at>issued_at)
         )",
        "CREATE INDEX rs_grant_session ON rs_grant(sid)",
        "GRANT SELECT ON rs_grant TO tor_app",
    ] {
        sqlx::query(sqlx::AssertSqlSafe(statement))
            .execute(&mut *owner)
            .await
            .unwrap();
    }
}

async fn persist_grant(
    owner: &mut PgConnection,
    tag: tor_recommendations::domain::flow_engine::reading_session::grant::Tag,
    grant: tor_recommendations::domain::flow_engine::reading_session::grant::Grant,
) {
    let record = grant.record();
    sqlx::query(
        "INSERT INTO rs_grant(tag,sid,edition,epoch,binding,started_at,key_id,issued_at,expires_at)
         VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9)",
    )
    .bind(tag.as_slice())
    .bind(i64::try_from(record.scope.session_id).unwrap())
    .bind(i64::try_from(record.scope.edition_id).unwrap())
    .bind(i64::try_from(record.scope.epoch).unwrap())
    .bind(record.scope.binding.as_slice())
    .bind(i64::try_from(record.scope.session_started_at).unwrap())
    .bind(i64::from(record.key_id))
    .bind(i64::try_from(record.issued_at).unwrap())
    .bind(i64::try_from(record.expires_at).unwrap())
    .execute(&mut *owner)
    .await
    .unwrap();
}

/// Resolve only the opaque tag from the request. Binding and current epoch
/// come from trusted server context. Issuance/revocation must take the same
/// session lock before changing grant rows. No browser-supplied scope.
async fn apply_signed_live(
    conn: &mut PgConnection,
    ring: &tor_recommendations::domain::flow_engine::reading_session::grant::GrantKeyring,
    live_binding: [u8; 32],
    live_epoch: u64,
    bytes: &[u8],
) -> Option<(u64, u64)> {
    use tor_recommendations::domain::flow_engine::reading_session::{
        grant::{Grant, GrantRecord, Scope},
        transport::SignedFrame,
    };
    let packet = SignedFrame::decode(bytes)?;
    let mut tx = conn.begin().await.unwrap();
    let sid: i64 = sqlx::query_scalar("SELECT sid FROM rs_grant WHERE tag=$1")
        .bind(packet.tag.as_slice())
        .fetch_optional(&mut *tx)
        .await
        .unwrap()?;
    let row: Option<(i64, i64, i64, Option<i64>)> = sqlx::query_as(
        "SELECT epoch,started_at,last_seen,closed_at
         FROM rs_session WHERE sid=$1 FOR UPDATE",
    )
    .bind(sid)
    .fetch_optional(&mut *tx)
    .await
    .unwrap();
    let (epoch, started, seen, closed) = row?;
    // Re-resolve the immutable issuer record under the live session lock.
    let row: Option<IssuerRow> = sqlx::query_as(
        "SELECT edition,epoch,binding,started_at,key_id,issued_at,expires_at
         FROM rs_grant WHERE tag=$1 AND sid=$2",
    )
    .bind(packet.tag.as_slice())
    .bind(sid)
    .fetch_optional(&mut *tx)
    .await
    .unwrap();
    let (edition, grant_epoch, binding, grant_started, key_id, issued, expires) = row?;
    let scope = Scope {
        session_id: u64::try_from(sid).ok()?,
        edition_id: u64::try_from(edition).ok()?,
        epoch: u64::try_from(grant_epoch).ok()?,
        binding: binding.try_into().ok()?,
        session_started_at: u64::try_from(grant_started).ok()?,
    };
    let grant = Grant::restore(GrantRecord {
        scope,
        key_id: u32::try_from(key_id).ok()?,
        issued_at: u64::try_from(issued).ok()?,
        expires_at: u64::try_from(expires).ok()?,
    })?;
    let now: i64 =
        sqlx::query_scalar("SELECT floor(extract(epoch FROM clock_timestamp()))::bigint")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    if closed.is_some()
        || now < seen
        || now - seen >= IDLE_SECONDS
        || now - started >= 86400
        || u64::try_from(epoch).ok()? != live_epoch
    {
        return None;
    }
    let live_scope = Scope {
        epoch: live_epoch,
        binding: live_binding,
        session_started_at: u64::try_from(started).ok()?,
        ..scope
    };
    let frame = ring.admit(
        grant,
        &packet.tag,
        live_scope,
        u64::try_from(now).ok()?,
        &packet.frame.encode(),
    )?;
    let (window, foreground, engaged, segments) = frame.parts();
    let claim = Claim {
        sid,
        edition,
        window: i64::try_from(window).ok()?,
        foreground: i32::try_from(foreground).ok()?,
        engaged: i32::try_from(engaged).ok()?,
        segments: i32::from(segments),
    };
    let changed = apply_locked(&mut tx, claim, now).await?;
    tx.commit().await.unwrap();
    Some(changed)
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn reading_session_signed_live_admission_caps_edition_state() {
    use tor_recommendations::domain::flow_engine::reading_session::grant::{
        GrantKey, GrantKeyring, Scope,
    };
    let fixture = Fixture::new(1).await;
    let schema = format!("fn_reading_signed_{}", fixture.actor);
    let mut owner = fixture.flow_next_owner().await;
    install(&mut owner, &schema).await;
    install_lifecycle(&mut owner).await;
    install_grants(&mut owner).await;
    let mut conn = app(&schema).await;
    let now: i64 =
        sqlx::query_scalar("SELECT floor(extract(epoch FROM clock_timestamp()))::bigint")
            .fetch_one(&mut conn)
            .await
            .unwrap();
    sqlx::query(
        "INSERT INTO rs_session(sid,epoch,started_at,last_seen)
         VALUES(1,1,$1-120,$1-120)",
    )
    .bind(now)
    .execute(&mut conn)
    .await
    .unwrap();
    let scope = Scope {
        session_id: 1,
        edition_id: 1,
        epoch: 1,
        binding: [9; 32],
        session_started_at: u64::try_from(now - 120).unwrap(),
    };
    let ring = GrantKeyring::new(GrantKey::new(1, [7; 32]).unwrap(), None).unwrap();
    let (tag, grant) = ring.issue(scope, u64::try_from(now - 90).unwrap()).unwrap();
    persist_grant(&mut owner, tag, grant).await;
    let slot = u64::try_from(now).unwrap() / 30 - 1;
    let window = slot / WINDOW_SLOTS * WINDOW_SLOTS;
    let bit = 1 << (slot - window);
    use tor_recommendations::domain::flow_engine::reading_session::transport::SignedFrame;
    let frame = ReadingFrame::new(window, bit, bit, 1).unwrap();
    let bytes = SignedFrame { tag, frame }.encode();
    assert_eq!(
        apply_signed_live(&mut conn, &ring, scope.binding, scope.epoch, &bytes[..51]).await,
        None
    );
    let mut forged = bytes;
    forged[1] ^= 1;
    assert_eq!(
        apply_signed_live(&mut conn, &ring, scope.binding, scope.epoch, &forged).await,
        None
    );
    assert_eq!(
        apply_signed_live(&mut conn, &ring, [8; 32], scope.epoch, &bytes).await,
        None
    );
    assert_eq!(read(&mut conn).await, Oracle::default());
    // Drop the original connection and rotate the keyring. The stored
    // issuer record, not an in-memory Grant, authorizes a valid replay.
    conn.close().await.unwrap();
    let mut conn = app(&schema).await;
    let ring = GrantKeyring::new(
        GrantKey::new(2, [8; 32]).unwrap(),
        Some(GrantKey::new(1, [7; 32]).unwrap()),
    )
    .unwrap();
    assert_eq!(
        apply_signed_live(&mut conn, &ring, scope.binding, scope.epoch, &bytes).await,
        Some((1, 1))
    );
    assert_eq!(
        apply_signed_live(&mut conn, &ring, scope.binding, scope.epoch, &bytes).await,
        Some((0, 0))
    );
    // Fill the remaining edition budget using only disposable fixture data.
    sqlx::query(
        "INSERT INTO rs_edition(sid,edition,segments)
         SELECT 1,edition,1 FROM generate_series(2::bigint,$1) edition",
    )
    .bind(MAX_EDITIONS)
    .execute(&mut conn)
    .await
    .unwrap();
    let outside = Scope {
        edition_id: u64::try_from(MAX_EDITIONS + 1).unwrap(),
        ..scope
    };
    let (other_tag, other_grant) = ring
        .issue(outside, u64::try_from(now - 90).unwrap())
        .unwrap();
    persist_grant(&mut owner, other_tag, other_grant).await;
    let before = read(&mut conn).await;
    let outside_bytes = SignedFrame {
        tag: other_tag,
        frame,
    }
    .encode();
    assert_eq!(
        apply_signed_live(
            &mut conn,
            &ring,
            outside.binding,
            outside.epoch,
            &outside_bytes
        )
        .await,
        None
    );
    assert_eq!(read(&mut conn).await, before);
    let enrich = SignedFrame {
        tag,
        frame: ReadingFrame::new(window, bit, bit, 3).unwrap(),
    }
    .encode();
    assert_eq!(
        apply_signed_live(&mut conn, &ring, scope.binding, scope.epoch, &enrich).await,
        Some((0, 1))
    );
    // The request role cannot mint a grant or modify a stored expiry.
    assert!(sqlx::query("UPDATE rs_grant SET expires_at=expires_at+1")
        .execute(&mut conn)
        .await
        .is_err());
    sqlx::query("UPDATE rs_session SET epoch=2 WHERE sid=1")
        .execute(&mut conn)
        .await
        .unwrap();
    assert_eq!(
        apply_signed_live(&mut conn, &ring, scope.binding, scope.epoch, &bytes).await,
        None
    );
    sqlx::query("UPDATE rs_session SET epoch=1 WHERE sid=1")
        .execute(&mut conn)
        .await
        .unwrap();
    assert_eq!(
        apply_signed_live(&mut conn, &ring, scope.binding, scope.epoch, &bytes).await,
        Some((0, 0))
    );
    // Revoke a grant that was actually accepted, not the over-capacity one.
    let before = read(&mut conn).await;
    let mut revoke = owner.begin().await.unwrap();
    sqlx::query("SELECT sid FROM rs_session WHERE sid=1 FOR UPDATE")
        .fetch_one(&mut *revoke)
        .await
        .unwrap();
    sqlx::query("DELETE FROM rs_grant WHERE tag=$1")
        .bind(tag.as_slice())
        .execute(&mut *revoke)
        .await
        .unwrap();
    revoke.commit().await.unwrap();
    assert_eq!(
        apply_signed_live(&mut conn, &ring, scope.binding, scope.epoch, &bytes).await,
        None
    );
    assert_eq!(read(&mut conn).await, before);
    conn.close().await.unwrap();
    sqlx::query(sqlx::AssertSqlSafe(format!("DROP SCHEMA {schema} CASCADE")))
        .execute(&mut owner)
        .await
        .unwrap();
    owner.close().await.unwrap();
    fixture.cleanup().await;
    writeln!(
        std::io::stdout().lock(),
        "FLOW_READING_SESSION_SIGNED_LIVE_OK epoch=true cap=512 replay=true durable_grant=true"
    )
    .unwrap();
}
