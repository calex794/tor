//! Durable source and settlement boundaries in a disposable schema.
use super::*;

#[tokio::test]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn compact_health_requires_own_epoch_grace_and_settled_pages() {
    let f = Fixture::new(&[
        "flow_observation_epochs",
        "flow_observation_health_hourly",
        "flow_engine_pages",
    ])
    .await;
    let legacy = PgExposureHealth::new(f.pool.clone());
    let compact = legacy.clone().with_compact_health();
    let until = anchor(&f).await;
    let end = until * 1000;
    let from = end - 172_800_000;
    let old = interval(&f, from, end + 932_000, end + 962_000).await;
    assert!(legacy.report(1, until).await.unwrap().current.complete(1));
    assert_eq!(
        compact
            .report(1, until)
            .await
            .unwrap()
            .current
            .confirmed_hours,
        0
    );
    let epoch: i64 = sqlx::query_scalar(
        "INSERT INTO flow_observation_epochs(started_ms,confirmed_ms,lease_until_ms,compact_mode)
         VALUES($1,$2,$3,true) RETURNING epoch",
    )
    .bind(from)
    .bind(end + 931_999)
    .bind(end + 962_000)
    .fetch_one(&f.pool)
    .await
    .unwrap();
    let short = compact.report(1, until).await.unwrap();
    assert_eq!(short.current.confirmed_hours, 23);
    assert!(short.previous.complete(1));
    sqlx::query("UPDATE flow_observation_epochs SET confirmed_ms=$2 WHERE epoch=$1")
        .bind(epoch)
        .bind(end + 932_000)
        .execute(&f.pool)
        .await
        .unwrap();
    assert!(compact.report(1, until).await.unwrap().current.complete(1));

    // An unsettled retained page invalidates exactly its own issuance hour.
    // The local clone intentionally has no traffic or worker draining it.
    sqlx::query(
        "INSERT INTO flow_engine_pages(digest,shard,key_id,nonce,manifest,cards,issued_ms,expires_ms)
         VALUES(decode(repeat('00',32),'hex'),0,1,decode(repeat('01',32),'hex'),
                decode(repeat('02',11),'hex'),1,$1,$1+900000)",
    )
    .bind(end - 7_200_000)
    .execute(&f.pool)
    .await
    .unwrap();
    let held = compact.report(1, until).await.unwrap();
    assert_eq!(held.current.confirmed_hours, 23);
    assert!(held.previous.complete(1));
    assert!(legacy.report(1, until).await.unwrap().current.complete(1));
    sqlx::query("DELETE FROM flow_engine_pages")
        .execute(&f.pool)
        .await
        .unwrap();

    // Legacy failure cannot invalidate compact, nor can a compact failure
    // be hidden by a fully confirmed legacy lease.
    sqlx::query(
        "INSERT INTO flow_observation_health_hourly(epoch,bucket_ms,failed) VALUES($1,$2,true)",
    )
    .bind(old)
    .bind(end - 7_200_000)
    .execute(&f.pool)
    .await
    .unwrap();
    assert!(compact.report(1, until).await.unwrap().current.complete(1));
    sqlx::query(
        "INSERT INTO flow_observation_health_hourly(epoch,bucket_ms,lost) VALUES($1,$2,true)",
    )
    .bind(epoch)
    .bind(end - 3_600_000)
    .execute(&f.pool)
    .await
    .unwrap();
    let failed = compact.report(1, until).await.unwrap();
    assert_eq!(failed.current.loss_hours, 1);
    assert_eq!(failed.current.error_hours, 0);
    assert!(!failed.current.complete(1));

    assert_eq!(
        legacy.begin_checkpoint(epoch).await.err(),
        Some(ExposureError::Invalid)
    );
    f.cleanup().await;
}
