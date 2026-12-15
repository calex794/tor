//! Installed organic journal under the real restricted application role.
use super::*;
use sha2::{Digest, Sha256};
use tor_recommendations::{
    domain::{
        exposure_health::HealthCounters,
        flow_engine::witness::{Key, Keyring, Tag},
    },
    repositories::exposure::{EngineReceipt, PgExposureHealth, PgFlowEngine},
    services::exposure::worker_registration_key,
};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn engine_durable_receipts_and_grouped_rollup() {
    let f = Fixture::new(2).await;
    let health = PgExposureHealth::new(f.pool.clone());
    let now = health.clock_ms().await.unwrap();
    let lease = health.start_epoch(&worker_registration_key().unwrap(), None, now, HealthCounters::default())
        .await.unwrap();
    let store = PgFlowEngine::new(f.pool.clone());
    let old = Key::new(7, [7; 32]).unwrap();
    let keys = Keyring::new(old.clone(), None).unwrap();
    let rotated = Keyring::new(Key::new(8, [8; 32]).unwrap(), Some(old)).unwrap();
    let mut cards = vec![f.card(0); 65];
    cards[64] = f.card(1);
    let tag = store.register_organic(&keys, &cards, lease.epoch).await.unwrap();
    let digest: Tag = Sha256::digest(tag).into();
    let source = include_str!("../../../../tests/load/flow_next_wire/vector.hex").trim();
    let mut frame: Vec<u8> = (0..source.len()).step_by(2)
        .map(|i| u8::from_str_radix(&source[i..i+2],16).unwrap()).collect();
    frame[4..36].copy_from_slice(&tag);
    tokio::time::sleep(Duration::from_millis(1050)).await;
    sqlx::query("UPDATE books SET admin_hold=true WHERE id=$1")
        .bind(f.books[1]).execute(&f.pool).await.unwrap();
    let first = [1, 0, 1 << 7];
    assert_eq!(store.append_organic(&keys, &frame, None, lease.epoch).await.unwrap(), EngineReceipt::Stored(first));
    sqlx::query("UPDATE books SET admin_hold=false WHERE id=$1")
        .bind(f.books[1]).execute(&f.pool).await.unwrap();
    let reopened = PgFlowEngine::new(f.pool.clone());
    assert_eq!(reopened.append_organic(&rotated, &frame, None, lease.epoch).await.unwrap(), EngineReceipt::Existing(first));
    let mut changed = frame.clone();
    changed[64] ^= 1;
    assert_eq!(reopened.append_organic(&rotated, &changed, None, lease.epoch).await.unwrap(), EngineReceipt::Conflict);
    frame[2] = 18;
    let high = 1_u128 << 64;
    assert_eq!(reopened.append_organic(&rotated, &frame, None, lease.epoch).await.unwrap(), EngineReceipt::Stored([1 | high, high, 1 << 7]));
    assert!(reopened.project_next().await.unwrap());
    assert!(!reopened.project_next().await.unwrap());
    for (index, expected) in [(0, (64, 2, 0, 1, 2)), (1, (1, 1, 1, 0, 0))] {
        let actual: (i64, i64, i64, i64, i64) = sqlx::query_as(
            "SELECT opportunities,rendered,views,clicks,duplicate_bits FROM public.flow_engine_hourly WHERE book_id=$1",
        )
        .bind(f.books[index]).fetch_one(&f.pool).await.unwrap();
        assert_eq!(actual, expected);
    }
    assert!(!reopened.reap_next(30_000).await.unwrap());
    let pending: i64 = sqlx::query_scalar("SELECT sum(pending_receipts)::bigint FROM public.flow_engine_capacity")
        .fetch_one(&f.pool).await.unwrap();
    assert_eq!(pending, 0);
    // Test cleanup of its own still-live page. Runtime cleanup cannot reap it.
    let mut tx = f.pool.begin().await.unwrap();
    sqlx::query("DELETE FROM public.flow_engine_receipts WHERE page=$1")
        .bind(digest.as_slice()).execute(&mut *tx).await.unwrap();
    sqlx::query("DELETE FROM public.flow_engine_pages WHERE digest=$1")
        .bind(digest.as_slice()).execute(&mut *tx).await.unwrap();
    sqlx::query("UPDATE public.flow_engine_capacity SET live_cards=live_cards-65 WHERE shard=$1")
        .bind(i16::from(digest[0]%16)).execute(&mut *tx).await.unwrap();
    sqlx::query("DELETE FROM public.flow_engine_hourly WHERE book_id=ANY($1::bigint[])")
        .bind(&f.books).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    f.cleanup().await;
}
