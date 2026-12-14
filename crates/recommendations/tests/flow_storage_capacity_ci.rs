//! Evidence only, guarded fresh PG18 fixture. Never alter production limits.
use sqlx::{PgPool, postgres::PgPoolOptions};
use std::time::{Duration, Instant};
use tor_contracts::exposure::{CardObservation, ExposureSurface};
use tor_recommendations::{
    domain::{exposure::{ExposureError, MAX_PENDING_PROOFS, PROOF_TTL_SECONDS}, exposure_health::HealthCounters},
    repositories::exposure::{PgExposure, PgExposureHealth},
    services::exposure::{issue, worker_registration_key},
};

const URL: &str = "postgresql://tor_app:tor-load-ci-app@127.0.0.1:5432/tor_ci";

#[derive(Debug, Clone, Copy)]
struct Ledger {
    live: i64,
    opportunities: i64,
    expired: i64,
    unobserved: i64,
}

async fn ledger(pool: &PgPool) -> Ledger {
    let (live, rows, opportunities, expired, unobserved, viewed, rendered):
        (i64, i64, i64, i64, i64, i64, i64) = sqlx::query_as(
        "SELECT s.live_proofs,
          (SELECT count(*) FROM flow_observation_proofs),
          (SELECT coalesce(sum(opportunities),0)::bigint FROM flow_observation_hourly),
          (SELECT count(*) FROM flow_observation_proofs WHERE expires_at<=clock_timestamp()),
          (SELECT coalesce(sum(expired_unobserved),0)::bigint FROM flow_observation_hourly),
          (SELECT coalesce(sum(views),0)::bigint FROM flow_observation_hourly),
          (SELECT coalesce(sum(rendered),0)::bigint FROM flow_observation_hourly)
         FROM flow_observation_state s WHERE singleton")
        .fetch_one(pool).await.unwrap();
    assert_eq!(live, rows, "state vs actual rows");
    assert!(live <= MAX_PENDING_PROOFS);
    assert_eq!(viewed, rendered, "fixture only seeds matched DOM/view bits");
    Ledger { live, opportunities, expired, unobserved }
}

async fn storage(pool: &PgPool, stage: &str) {
    let (heap, indexes, total, hourly): (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT pg_relation_size('flow_observation_proofs'),
                pg_indexes_size('flow_observation_proofs'),
                pg_total_relation_size('flow_observation_proofs'),
                pg_total_relation_size('flow_observation_hourly')")
        .fetch_one(pool).await.unwrap();
    let row = ledger(pool).await;
    println!("FLOW_STORAGE_BYTES stage={stage} live={} opportunities={} expired={} heap={heap} indexes={indexes} total={total} hourly={hourly}",
             row.live, row.opportunities, row.expired);
}

// Construct ONLY historical test data in the disposable fixture, including
// accurate counters and a single DB clock. Immutable metadata is never edited.
// All live registration and cleanup measurements use the actual Rust ports.
async fn fill(pool: &PgPool, target: i64, tag: &str, expired: bool) -> (i64, i64) {
    let before = ledger(pool).await;
    let n = target - before.live;
    assert!(n >= 0);
    if n == 0 { return (0, 0); }
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SELECT live_proofs FROM flow_observation_state WHERE singleton FOR UPDATE")
        .execute(&mut *tx).await.unwrap();
    let (inserted, unseen): (i64, i64) = sqlx::query_as(
        "WITH stamp AS MATERIALIZED (
           SELECT now()-CASE WHEN $3::boolean THEN interval '16 minutes' ELSE interval '1 minute' END AS issued
         ), added AS (
           INSERT INTO flow_observation_proofs(digest,book_id,surface,issued_at,expires_at,bucket,rendered,viewed)
           SELECT sha256(convert_to($2::text||':'||g,'UTF8')),100+g%4096,'home',s.issued,
             s.issued+interval '15 minutes',date_trunc('hour',s.issued AT TIME ZONE 'UTC') AT TIME ZONE 'UTC',
             g%3=0,g%3=0
           FROM generate_series(1,$1::bigint) g CROSS JOIN stamp s
           RETURNING bucket,book_id,surface,campaign_id,slot,rendered,viewed
         ), bumped AS (
           INSERT INTO flow_observation_hourly(bucket,book_id,surface,campaign_id,slot,opportunities,rendered,views)
           SELECT bucket,book_id,surface,campaign_id,slot,count(*),
                  count(*) FILTER(WHERE rendered),count(*) FILTER(WHERE viewed)
           FROM added GROUP BY 1,2,3,4,5
           ON CONFLICT(bucket,book_id,surface,campaign_id,slot) DO UPDATE SET
             opportunities=flow_observation_hourly.opportunities+EXCLUDED.opportunities,
             rendered=flow_observation_hourly.rendered+EXCLUDED.rendered,
             views=flow_observation_hourly.views+EXCLUDED.views
         )
         SELECT count(*),count(*) FILTER(WHERE NOT viewed) FROM added")
        .bind(n).bind(tag).bind(expired).fetch_one(&mut *tx).await.unwrap();
    assert_eq!(inserted, n);
    sqlx::query("UPDATE flow_observation_state SET live_proofs=live_proofs+$1 WHERE singleton")
        .bind(inserted).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let after = ledger(pool).await;
    assert_eq!(after.live, target);
    assert_eq!(after.opportunities-before.opportunities, n);
    (inserted, unseen)
}

fn proofs(n: usize, offset: usize) -> Vec<tor_recommendations::domain::exposure::IssuedObservation> {
    (0..n).map(|i| issue(CardObservation {
        book_id: (100 + (offset+i)%4096) as i64,
        surface: ExposureSurface::Home,
        editorial: None,
    }).unwrap().1).collect()
}

async fn epoch(health: &PgExposureHealth) -> i64 {
    let now = health.clock_ms().await.unwrap();
    health.start_epoch(&worker_registration_key().unwrap(), None, now,
        HealthCounters { dropped: 0, failed: 0 }).await.unwrap().epoch
}

async fn retire(health: &PgExposureHealth, id: i64, failed: i64) {
    health.retire_after_ingress_drained(id, HealthCounters { dropped: 0, failed })
        .await.unwrap();
}

fn percentile(times: &mut [u128], p: usize) -> u128 {
    times.sort_unstable();
    times[(times.len()*p).div_ceil(100)-1]
}

// Nine repeated calls per size, random proofs generated before timer.
// The outer 950ms matches the real worker; timeout commit ambiguity remains
// visible by reconciling acknowledgements against actual durable deltas.
async fn measure(pool: &PgPool, store: &PgExposure, health: &PgExposureHealth, stage: &str) -> i64 {
    let mut failures = 0_i64;
    for size in [1_usize, 16, 64] {
        let id = epoch(health).await;
        let before = ledger(pool).await;
        let mut times = Vec::new();
        let mut ack = 0_i64;
        let mut timeout = 0;
        let mut capacity = 0;
        let mut other = 0;
        let mut short = 0;
        for i in 0..9 {
            let items = proofs(size, i*size);
            let start = Instant::now();
            let result = tokio::time::timeout(Duration::from_millis(950),
                store.register_in_epoch(&items, id)).await;
            times.push(start.elapsed().as_micros());
            match result {
                Ok(Ok(n)) if n >= 0 && n <= size as i64 => {
                    ack += n;
                    short += size as i64-n;
                }
                Ok(Err(ExposureError::Capacity)) => capacity += size as i64,
                Err(_) => timeout += size as i64,
                _ => other += size as i64,
            }
        }
        let failed = short+capacity+timeout+other;
        retire(health, id, failed).await;
        let after = ledger(pool).await;
        let durable = after.opportunities-before.opportunities;
        assert_eq!(after.live-before.live, durable);
        assert!(durable>=ack && durable<=9*size as i64);
        println!("FLOW_STORAGE_REGISTER stage={stage} size={size} offered={} ack={ack} durable={durable} timeout={timeout} capacity={capacity} other={other} short={short} p50_us={} p95_us={}",
                 9*size, percentile(&mut times,50), percentile(&mut times,95));
        failures += failed;
    }
    failures
}

#[tokio::test]
#[ignore = "only exact disposable CI branch and seeded database"]
async fn actual_register_capacity_prune_recovery() {
    assert_eq!(std::env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
    assert_eq!(std::env::var("GITHUB_EVENT_NAME").as_deref(), Ok("pull_request"));
    assert_eq!(std::env::var("GITHUB_REPOSITORY").as_deref(), Ok("calex794/tor"));
    assert_eq!(std::env::var("GITHUB_HEAD_REF").as_deref(), Ok("i/tor-flow-storage-capacity-01"));
    assert_eq!(std::env::var("TEST_DATABASE_URL").as_deref(), Ok(URL));
    let scale: i64 = std::env::var("HOME_LOAD_BOOKS").unwrap().parse().unwrap();
    assert!([100_000,1_000_000].contains(&scale));
    let pool = PgPoolOptions::new().max_connections(1).connect(URL).await.unwrap();
    let role: String = sqlx::query_scalar("SELECT current_database()||'|'||current_user")
        .fetch_one(&pool).await.unwrap();
    assert_eq!(role, "tor_ci|tor_app");
    let store = PgExposure::new(pool.clone());
    let health = PgExposureHealth::new(pool.clone());
    assert!(store.available().await && health.available().await);
    assert_eq!(MAX_PENDING_PROOFS,100_000);
    assert_eq!(PROOF_TTL_SECONDS,900);
    let initial = ledger(&pool).await;
    assert_eq!((initial.live,initial.opportunities,initial.expired,initial.unobserved),(0,0,0,0));
    println!("FLOW_STORAGE_START books={scale}");
    let mut failures = measure(&pool,&store,&health,"empty").await;
    let (expired_count, expired_unseen) = fill(&pool,50_000,"expired",true).await;
    storage(&pool,"half").await;
    failures += measure(&pool,&store,&health,"half").await;
    fill(&pool,99_000,"near",false).await;
    storage(&pool,"near").await;
    failures += measure(&pool,&store,&health,"near").await;
    fill(&pool,MAX_PENDING_PROOFS,"full",false).await;
    storage(&pool,"full").await;

    let full = ledger(&pool).await;
    let id = epoch(&health).await;
    assert_eq!(store.register_in_epoch(&proofs(64,0),id).await,Err(ExposureError::Capacity));
    retire(&health,id,64).await;
    assert_eq!(ledger(&pool).await.live,full.live);
    assert_eq!(full.expired,expired_count);
    println!("FLOW_STORAGE_CAPACITY_VERIFIED live={} expired={}",full.live,full.expired);

    let started = Instant::now();
    let mut removed = 0_i64;
    let mut prune_times = Vec::new();
    let mut prune_failures = 0;
    let max_calls = (expired_count+999)/1000+5;
    for _ in 0..max_calls {
        if removed == expired_count { break; }
        let before = Instant::now();
        let result = tokio::time::timeout(Duration::from_millis(950),store.prune()).await;
        prune_times.push(before.elapsed().as_micros());
        match result {
            Ok(Ok(n)) => assert!(n<=1000),
            _ => prune_failures += 1,
        }
        // Reconcile durable outcome; an outer timeout may follow COMMIT.
        let now = ledger(&pool).await;
        removed = full.live-now.live;
        assert_eq!(now.opportunities,full.opportunities);
        assert_eq!(now.expired,expired_count-removed);
        assert!((0..=expired_count).contains(&removed));
    }
    println!("FLOW_STORAGE_PRUNE offered={expired_count} removed={removed} errors={prune_failures} calls={} elapsed_us={} p50_us={} p95_us={}",
        prune_times.len(),started.elapsed().as_micros(),percentile(&mut prune_times,50),percentile(&mut prune_times,95));
    let after = ledger(&pool).await;
    assert_eq!(removed,expired_count);
    assert_eq!(after.unobserved-full.unobserved,expired_unseen);
    assert_eq!(store.prune().await.unwrap(),0);
    storage(&pool,"after_prune").await;
    failures += measure(&pool,&store,&health,"recovered").await;
    storage(&pool,"recovered").await;
    println!("FLOW_STORAGE_PARITY_OK books={scale} removed={removed} unseen={expired_unseen} register_failures={failures} prune_failures={prune_failures}");
    assert_eq!(failures,0,"actual registration loss under isolated storage load");
    assert_eq!(prune_failures,0,"cleanup errors under isolated storage load");
    pool.close().await;
}
