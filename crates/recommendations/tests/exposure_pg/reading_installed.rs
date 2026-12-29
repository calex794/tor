//! Installed V3 schema, real FLOW fences and restricted application role.
use super::*;
use sha2::{Digest, Sha256};
use sqlx::{Connection, PgConnection};
use tor_recommendations::{
    domain::{
        exposure_health::HealthCounters,
        flow_engine::{
            reading_session::{
                grant::{GrantKeyring, Scope, Tag},
                transport::SignedFrame,
                ReadingFrame,
            },
            witness::{Key, Keyring},
        },
    },
    repositories::exposure::{PgExposureHealth, PgFlowEngine},
    services::exposure::worker_registration_key,
};

async fn issue(
    owner: &mut PgConnection,
    keys: &GrantKeyring,
    scope: Scope,
    issued: u64,
    ordinal: i16,
) -> Tag {
    let (tag, grant) = keys.issue(scope, issued).unwrap();
    let record = grant.record();
    sqlx::query(
        "INSERT INTO public.flow_reading_grants
         (digest,sid,ordinal,edition,key_id,issued_at,expires_at) VALUES($1,$2,$3,$4,$5,$6,$7)",
    )
    .bind(Sha256::digest(tag).to_vec())
    .bind(i64::try_from(scope.session_id).unwrap())
    .bind(ordinal)
    .bind(i64::try_from(scope.edition_id).unwrap())
    .bind(i64::from(record.key_id))
    .bind(i64::try_from(issued).unwrap())
    .bind(i64::try_from(record.expires_at).unwrap())
    .execute(owner)
    .await
    .unwrap();
    tag
}

async fn totals(pool: &PgPool) -> (i64, i64, i64, i64, i64) {
    sqlx::query_as(
        "SELECT coalesce(sum(sessions),0)::bigint,coalesce(sum(foreground_slots),0)::bigint,
           coalesce(sum(engaged_slots),0)::bigint,coalesce(sum(edition_count),0)::bigint,
           coalesce(sum(segment_bits),0)::bigint FROM public.flow_reading_daily",
    )
    .fetch_one(pool)
    .await
    .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn reading_installed_atomic_admission_and_retention() {
    let f = Fixture::new(1).await;
    let mut owner = f.flow_next_owner().await;
    let health = PgExposureHealth::new(f.pool.clone());
    let ms = health.clock_ms().await.unwrap();
    let epoch = health
        .start_epoch(
            &worker_registration_key().unwrap(),
            None,
            ms,
            HealthCounters::default(),
        )
        .await
        .unwrap()
        .epoch;
    let store = PgFlowEngine::new(f.pool.clone());
    let now = u64::try_from(ms / 1000).unwrap();
    let sid = f.actor;
    let scope = Scope {
        session_id: u64::try_from(sid).unwrap(),
        edition_id: 1,
        epoch: u64::try_from(epoch).unwrap(),
        binding: [9; 32],
        session_started_at: now - 1200,
    };
    let old = Key::new(1, [7; 32]).unwrap();
    let keys = Keyring::new(old.clone(), None)
        .unwrap()
        .reading_grants()
        .unwrap();
    let rotated = Keyring::new(Key::new(2, [8; 32]).unwrap(), Some(old))
        .unwrap()
        .reading_grants()
        .unwrap();
    let restricted: bool = sqlx::query_scalar(
        "SELECT NOT has_table_privilege('public.flow_reading_grants','INSERT,UPDATE,DELETE')
          AND NOT has_table_privilege('public.flow_reading_sessions','INSERT')
          AND NOT has_column_privilege('public.flow_reading_sessions','epoch','UPDATE')",
    )
    .fetch_one(&f.pool)
    .await
    .unwrap();
    assert!(restricted);
    sqlx::query("INSERT INTO public.flow_reading_sessions(sid,epoch,started_at,last_seen) VALUES($1,$2,$3,$3)")
        .bind(sid).bind(epoch).bind(ms/1000-1200).execute(&mut owner).await.unwrap();
    let tag = issue(&mut owner, &keys, scope, now - 120, 1).await;
    let other = issue(
        &mut owner,
        &keys,
        Scope {
            edition_id: 2,
            ..scope
        },
        now - 120,
        2,
    )
    .await;
    let slot = now / 30 - 1;
    let window = slot / 30 * 30;
    let bit = 1 << (slot - window);
    let first = SignedFrame {
        tag,
        frame: ReadingFrame::new(window, bit, 0, 1).unwrap(),
    };
    let second = SignedFrame {
        tag: other,
        frame: ReadingFrame::new(window, bit, bit, 2).unwrap(),
    };
    let binding = scope.binding;
    assert_eq!(
        store
            .append_reading_batch(&keys, [8; 32], epoch, &[first])
            .await,
        Err(ExposureError::Forbidden)
    );
    assert_eq!(
        store
            .append_reading_batch(&keys, binding, epoch, &[first; 257])
            .await,
        Err(ExposureError::Invalid)
    );
    let forged = SignedFrame {
        tag: [0; 32],
        ..second
    };
    assert_eq!(
        store
            .append_reading_batch(&keys, binding, epoch, &[first, forged])
            .await,
        Err(ExposureError::Forbidden)
    );
    // One free edition slot, two distinct new editions. Checking each
    // claim against the pre-batch count in isolation would accept both.
    sqlx::query(
        "INSERT INTO flow_reading_editions(sid,edition,segments)
         SELECT $1,edition,1 FROM generate_series(3,513) edition",
    )
    .bind(sid)
    .execute(&mut owner)
    .await
    .unwrap();
    assert_eq!(
        store
            .append_reading_batch(&keys, binding, epoch, &[first, second, first])
            .await,
        Err(ExposureError::Capacity)
    );
    let removed = sqlx::query("DELETE FROM flow_reading_editions WHERE sid=$1 AND edition>=3")
        .bind(sid)
        .execute(&mut owner)
        .await
        .unwrap();
    assert_eq!(removed.rows_affected(), 511);
    let excess: Vec<_> = (1..=65)
        .map(|bits| SignedFrame {
            tag,
            frame: ReadingFrame::new(window, bit, 0, bits).unwrap(),
        })
        .collect();
    assert_eq!(
        store
            .append_reading_batch(&keys, binding, epoch, &excess)
            .await,
        Err(ExposureError::Capacity)
    );
    // Neither rejection may leave receipts or extend the session.
    let unacknowledged: bool = sqlx::query_scalar(
        "SELECT last_seen=started_at AND NOT EXISTS (
           SELECT 1 FROM flow_reading_receipts JOIN flow_reading_grants USING(digest)
           WHERE sid=$1) FROM flow_reading_sessions WHERE sid=$1",
    )
    .bind(sid)
    .fetch_one(&f.pool)
    .await
    .unwrap();
    assert!(unacknowledged);
    // Block the last write. Projection and last_seen must roll back together.
    let mut held = owner.begin().await.unwrap();
    sqlx::query("LOCK TABLE public.flow_reading_receipts IN SHARE MODE")
        .execute(&mut *held)
        .await
        .unwrap();
    assert_eq!(
        store
            .append_reading_batch(&keys, binding, epoch, &[first, second])
            .await,
        Err(ExposureError::Unavailable)
    );
    held.rollback().await.unwrap();
    let untouched: bool = sqlx::query_scalar(
        "SELECT last_seen=started_at AND NOT EXISTS(SELECT 1 FROM flow_reading_time WHERE sid=$1)
           AND NOT EXISTS(SELECT 1 FROM flow_reading_editions WHERE sid=$1)
           FROM flow_reading_sessions WHERE sid=$1",
    )
    .bind(sid)
    .fetch_one(&f.pool)
    .await
    .unwrap();
    assert!(untouched);
    let batch = [first, second, first];
    assert_eq!(
        store
            .append_reading_batch(&keys, binding, epoch, &batch)
            .await,
        Ok((1, 2))
    );
    let restarted = PgFlowEngine::new(f.pool.clone());
    assert_eq!(
        restarted
            .append_reading_batch(&rotated, binding, epoch, &batch)
            .await,
        Ok((0, 0))
    );
    assert_eq!(
        restarted
            .append_reading_batch(&rotated, [8; 32], epoch, &batch)
            .await,
        Err(ExposureError::Forbidden)
    );
    let receipt_bytes: i64 = sqlx::query_scalar(
        "SELECT sum(octet_length(frames)) FROM flow_reading_receipts JOIN flow_reading_grants USING(digest) WHERE sid=$1",
    ).bind(sid).fetch_one(&f.pool).await.unwrap();
    assert_eq!(receipt_bytes, 38);

    // Reconstruct a committed, now expired grant without sleeping 15 minutes.
    let past = issue(&mut owner, &keys, scope, now - 1100, 3).await;
    let old_frame = ReadingFrame::new((now - 1000) / 900 * 30, 0, 0, 1).unwrap();
    let old_packet = SignedFrame {
        tag: past,
        frame: old_frame,
    };
    sqlx::query("INSERT INTO flow_reading_receipts(digest,frames) VALUES($1,$2)")
        .bind(Sha256::digest(past).to_vec())
        .bind(old_frame.encode().as_slice())
        .execute(&mut owner)
        .await
        .unwrap();
    assert_eq!(
        store
            .append_reading_batch(&rotated, binding, epoch, &[old_packet])
            .await,
        Ok((0, 0))
    );
    let changed = SignedFrame {
        tag: past,
        frame: ReadingFrame::new(old_frame.parts().0, 0, 0, 3).unwrap(),
    };
    assert_eq!(
        store
            .append_reading_batch(&rotated, binding, epoch, &[changed])
            .await,
        Err(ExposureError::Expired)
    );
    // Revoke an accepted grant under the same lock as the writer.
    let mut revoke = owner.begin().await.unwrap();
    sqlx::query("SELECT sid FROM flow_reading_sessions WHERE sid=$1 FOR UPDATE")
        .bind(sid)
        .fetch_one(&mut *revoke)
        .await
        .unwrap();
    sqlx::query("DELETE FROM flow_reading_grants WHERE digest=$1")
        .bind(Sha256::digest(tag).to_vec())
        .execute(&mut *revoke)
        .await
        .unwrap();
    revoke.commit().await.unwrap();
    assert_eq!(
        store
            .append_reading_batch(&keys, binding, epoch, &[first])
            .await,
        Err(ExposureError::Forbidden)
    );

    // Age just this fixture. A concurrent writer makes it ineligible for
    // this sweep, then exactly one finalization survives detail erasure.
    let before = totals(&f.pool).await;
    assert!(matches!(
        store.reading_session_report(91).await,
        Err(ExposureError::Invalid)
    ));
    let before_report = store.reading_session_report(7).await.unwrap();
    sqlx::query("UPDATE flow_reading_sessions SET started_at=$2,last_seen=$2 WHERE sid=$1")
        .bind(sid)
        .bind(ms / 1000 - 1900)
        .execute(&mut owner)
        .await
        .unwrap();
    let mut writer = owner.begin().await.unwrap();
    sqlx::query("SELECT sid FROM flow_reading_sessions WHERE sid=$1 FOR UPDATE")
        .bind(sid)
        .fetch_one(&mut *writer)
        .await
        .unwrap();
    assert_eq!(store.maintain_reading_sessions().await.unwrap(), (0, 0));
    writer.rollback().await.unwrap();
    assert_eq!(store.maintain_reading_sessions().await.unwrap(), (1, 0));
    assert_eq!(store.maintain_reading_sessions().await.unwrap(), (0, 0));
    let after = (
        before.0 + 1,
        before.1 + 1,
        before.2 + 1,
        before.3 + 2,
        before.4 + 2,
    );
    assert_eq!(totals(&f.pool).await, after);
    let after_report = store.reading_session_report(7).await.unwrap();
    let closed_day = after_report.until_day - 1;
    let baseline = before_report
        .rows
        .iter()
        .find(|row| row.close_day == closed_day);
    let row = after_report
        .rows
        .iter()
        .find(|row| row.close_day == closed_day)
        .unwrap();
    assert_eq!(row.sessions, baseline.map_or(0, |row| row.sessions) + 1);
    assert_eq!(
        row.foreground_slots,
        baseline.map_or(0, |row| row.foreground_slots) + 1
    );
    assert_eq!(
        row.engaged_slots,
        baseline.map_or(0, |row| row.engaged_slots) + 1
    );
    assert_eq!(
        row.edition_count,
        baseline.map_or(0, |row| row.edition_count) + 2
    );
    assert_eq!(
        row.segment_bits,
        baseline.map_or(0, |row| row.segment_bits) + 2
    );
    assert_eq!(
        store
            .append_reading_batch(&keys, binding, epoch, &[second])
            .await,
        Err(ExposureError::Expired)
    );
    sqlx::query("UPDATE flow_reading_sessions SET started_at=$2,last_seen=$2,closed_at=$2+1900 WHERE sid=$1")
        .bind(sid).bind(ms/1000-270000).execute(&mut owner).await.unwrap();
    assert_eq!(store.maintain_reading_sessions().await.unwrap(), (0, 1));
    let erased: bool = sqlx::query_scalar(
        "SELECT NOT EXISTS(SELECT 1 FROM flow_reading_sessions WHERE sid=$1)
           AND NOT EXISTS(SELECT 1 FROM flow_reading_time WHERE sid=$1)
           AND NOT EXISTS(SELECT 1 FROM flow_reading_editions WHERE sid=$1)
           AND NOT EXISTS(SELECT 1 FROM flow_reading_grants WHERE sid=$1)
           AND NOT EXISTS(SELECT 1 FROM flow_reading_receipts WHERE digest=$2 OR digest=$3)",
    )
    .bind(sid)
    .bind(Sha256::digest(other).to_vec())
    .bind(Sha256::digest(past).to_vec())
    .fetch_one(&f.pool)
    .await
    .unwrap();
    assert!(erased);
    assert_eq!(totals(&f.pool).await, after);
    assert_eq!(
        store.reading_session_report(7).await.unwrap().rows,
        after_report.rows
    );
    owner.close().await.unwrap();
    f.cleanup().await;
    println!("FLOW_READING_INSTALLED_OK atomic=true batch_caps=true rotation=true exact_replay=true revocation=true ttl=true");
}
