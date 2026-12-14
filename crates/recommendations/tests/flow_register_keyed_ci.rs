//! Evidence only: real repository calls on fresh guarded PG18 fixtures.
use sqlx::{PgPool, postgres::PgPoolOptions};
use std::{collections::BTreeMap, time::{Duration, Instant}};
use tor_contracts::exposure::{CardObservation, EditorialPlacement, ExposureSurface, PromotionSlot};
use tor_recommendations::{
    domain::{exposure::{ExposureError, IssuedObservation}, exposure_health::HealthCounters},
    repositories::exposure::{PgExposure, PgExposureHealth},
    services::exposure::{issue, worker_registration_key},
};

const URL: &str = "postgresql://tor_app:tor-load-ci-app@127.0.0.1:5432/tor_ci";
const REPEATS: usize = 9;

async fn counters(pool: &PgPool) -> (i64, i64) {
    let (live, rows, opportunities): (i64, i64, i64) = sqlx::query_as(
        "SELECT live_proofs,(SELECT count(*) FROM flow_observation_proofs),
         (SELECT coalesce(sum(opportunities),0)::bigint FROM flow_observation_hourly)
         FROM flow_observation_state WHERE singleton")
        .fetch_one(pool).await.unwrap();
    assert_eq!(live, rows);
    (live, opportunities)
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

async fn register(store: &PgExposure, items: &[IssuedObservation], id: i64, keyed: bool)
    -> Result<i64, ExposureError> {
    tokio::time::timeout(Duration::from_millis(950), async {
        if keyed {
            store.register_keyed_ci(items,id).await
        } else {
            store.register_in_epoch(items,id).await
        }
    }).await.unwrap_or(Err(ExposureError::Unavailable))
}

fn card(book_id: i64) -> CardObservation {
    CardObservation { book_id, surface: ExposureSurface::Home, editorial: None }
}

type Group = (i64,String,i64,String);
type ProofRow = (Vec<u8>,i64,String,i64,i64,String,bool);

fn expected_row(item: &IssuedObservation) -> ProofRow {
    let c = item.card;
    (item.digest.to_vec(), c.book_id, c.surface.as_str().into(),
     c.editorial.map_or(0, |e| e.campaign_id),
     c.editorial.map_or(0, |e| e.revision),
     c.editorial.map_or("", |e| e.slot.as_str()).into(), true)
}

async fn groups(pool: &PgPool) -> BTreeMap<Group,i64> {
    let rows: Vec<(i64,String,i64,String,i64)> = sqlx::query_as(
        "SELECT book_id,surface,campaign_id,slot,sum(opportunities)::bigint
         FROM flow_observation_hourly GROUP BY 1,2,3,4")
        .fetch_all(pool).await.unwrap();
    rows.into_iter().map(|(book,surface,campaign,slot,n)| ((book,surface,campaign,slot),n)).collect()
}

// The allowed flags come from deliberately constructed source cases, not
// from the candidate query. Compare immutable fields, exact per-group counts,
// initial event bits and DB-clock TTL. Re-register identical digests.
async fn parity(pool: &PgPool, store: &PgExposure, health: &PgExposureHealth,
                scale: i64, keyed: bool) {
    let editorial = CardObservation {
        book_id: 90001, surface: ExposureSurface::Home,
        editorial: Some(EditorialPlacement {
            campaign_id: 91, revision: 3, slot: PromotionSlot::HomeFeatured,
        }),
    };
    let cases = [
        (card(90001),true), // basic
        (card(90002),false), // held
        (card(90003),true), // adult
        (card(90004),false), // basic classified adult
        (card(90005),true), // pro-adult
        (card(scale+1),false), // absent
        (editorial,true),
        (CardObservation { surface: ExposureSurface::Search, ..card(90001) },true),
        (card(90001),true), // same book, different proof
    ];
    let items = cases.iter().map(|(c,_)| issue(*c).unwrap().1).collect::<Vec<_>>();
    let mut batch = items.clone();
    batch.push(items[0].clone()); // duplicate digest in a single batch
    let mut expected = items.iter().zip(cases).filter(|(_,(_,ok))| *ok)
        .map(|(item,_)| expected_row(item)).collect::<Vec<_>>();
    expected.sort();
    let accepted = expected.len() as i64;
    let before = counters(pool).await;
    let mut expected_groups = groups(pool).await;
    for (_,book,surface,campaign,_,slot,_) in &expected {
        *expected_groups.entry((*book,surface.clone(),*campaign,slot.clone())).or_default() += 1;
    }
    let id = epoch(health).await;
    assert_eq!(register(store,&batch,id,keyed).await,Ok(accepted));
    let hashes = items.iter().map(|p| p.digest.to_vec()).collect::<Vec<_>>();
    let mut actual: Vec<ProofRow> = sqlx::query_as(
        "SELECT digest,book_id,surface,campaign_id,campaign_revision,slot,
                expires_at=issued_at+interval '15 minutes'
                AND bucket=date_trunc('hour',issued_at AT TIME ZONE 'UTC') AT TIME ZONE 'UTC'
                AND NOT rendered AND NOT viewed AND NOT clicked
         FROM flow_observation_proofs WHERE digest=ANY($1::bytea[])")
        .bind(hashes).fetch_all(pool).await.unwrap();
    actual.sort();
    assert_eq!(actual,expected);
    assert_eq!(groups(pool).await,expected_groups);
    assert_eq!(counters(pool).await,(before.0+accepted,before.1+accepted));
    assert_eq!(register(store,&batch,id,keyed).await,Ok(0));
    assert_eq!(groups(pool).await,expected_groups);
    assert_eq!(counters(pool).await,(before.0+accepted,before.1+accepted));
    retire(health,id,2*batch.len() as i64-accepted).await;
    // Both arms still honor the final epoch retirement boundary.
    assert_eq!(register(store,&[issue(card(90001)).unwrap().1],id,keyed).await,
               Err(ExposureError::Unavailable));
    assert_eq!(counters(pool).await,(before.0+accepted,before.1+accepted));
    println!("FLOW_KEYED_PARITY variant={} cases={} accepted={accepted} replay=0",
             if keyed {"keyed"} else {"original"},batch.len());
}

fn percentile(times: &mut [u128], p: usize) -> u128 {
    times.sort_unstable();
    times[(times.len()*p).div_ceil(100)-1]
}

async fn measure(pool: &PgPool, store: &PgExposure, health: &PgExposureHealth,
                 size: usize, repeated: bool) -> i64 {
    let before = counters(pool).await;
    let id = epoch(health).await;
    let mut times = [Vec::new(),Vec::new()];
    let mut acks = [0_i64;2];
    let mut errors = [0_i64;2];
    // Warm both SQL statements on the SAME connection. A single measured
    // transaction never runs across a deliberately different snapshot.
    for variant in [0,1] {
        for _ in 0..6 {
            let items = (0..size).map(|i| issue(card(100+i as i64)).unwrap().1).collect::<Vec<_>>();
            assert_eq!(register(store,&items,id,variant==1).await,Ok(size as i64));
        }
    }
    for i in 0..REPEATS {
        let order = if i%2==0 {[0,1]} else {[1,0]};
        for variant in order {
            let items = (0..size).map(|n| {
                let b = if repeated { 100+(n%4) as i64 } else { 100+((i*size+n)%4096) as i64 };
                issue(card(b)).unwrap().1
            }).collect::<Vec<_>>();
            let start = Instant::now();
            let result = register(store,&items,id,variant==1).await;
            times[variant].push(start.elapsed().as_micros());
            match result {
                Ok(n) if n==size as i64 => acks[variant]+=n,
                _ => errors[variant]+=size as i64,
            }
        }
    }
    let after = counters(pool).await;
    let warm = 12*size as i64;
    let durable = after.1-before.1;
    assert_eq!(after.0-before.0,durable);
    assert!(durable>=warm+acks.iter().sum::<i64>());
    assert!(durable<=warm+2*(REPEATS*size) as i64);
    retire(health,id,errors.iter().sum()).await;
    for variant in [0,1] {
        println!("FLOW_KEYED_TIMING variant={} size={size} repeated={repeated} offered={} ack={} errors={} p50_us={} p95_us={} paired_durable={durable} warm={warm}",
            if variant==0 {"original"} else {"keyed"}, REPEATS*size, acks[variant], errors[variant],
            percentile(&mut times[variant],50),percentile(&mut times[variant],95));
    }
    errors.iter().sum()
}

#[tokio::test]
#[ignore = "only exact disposable CI branch and seeded database"]
async fn register_keyed_parity_and_scaling() {
    assert_eq!(std::env::var("GITHUB_ACTIONS").as_deref(),Ok("true"));
    assert_eq!(std::env::var("GITHUB_EVENT_NAME").as_deref(),Ok("pull_request"));
    assert_eq!(std::env::var("GITHUB_REPOSITORY").as_deref(),Ok("calex794/tor"));
    assert_eq!(std::env::var("GITHUB_HEAD_REF").as_deref(),Ok("i/tor-flow-register-keyed-01"));
    assert_eq!(std::env::var("TEST_DATABASE_URL").as_deref(),Ok(URL));
    let scale: i64 = std::env::var("HOME_LOAD_BOOKS").unwrap().parse().unwrap();
    assert!([100_000,1_000_000].contains(&scale));
    let pool = PgPoolOptions::new().max_connections(1).connect(URL).await.unwrap();
    let role: String = sqlx::query_scalar("SELECT current_database()||'|'||current_user")
        .fetch_one(&pool).await.unwrap();
    assert_eq!(role,"tor_ci|tor_app");
    let store = PgExposure::new(pool.clone());
    let health = PgExposureHealth::new(pool.clone());
    assert!(store.available().await && health.available().await);
    assert_eq!(counters(&pool).await,(0,0));
    sqlx::query("UPDATE books SET admin_hold=true WHERE id=90002")
        .execute(&pool).await.unwrap();
    sqlx::query("UPDATE books SET access_level='adult' WHERE id=90003")
        .execute(&pool).await.unwrap();
    sqlx::query("UPDATE books SET access_level='pro_adult' WHERE id=90005")
        .execute(&pool).await.unwrap();
    sqlx::query("INSERT INTO book_recommendation_audiences(book_id,audience) VALUES(90004,'adult')")
        .execute(&pool).await.unwrap();
    for keyed in [false,true] {
        parity(&pool,&store,&health,scale,keyed).await;
    }
    let mut errors = 0;
    for size in [1,16,64] {
        for repeated in [false,true] {
            errors+=measure(&pool,&store,&health,size,repeated).await;
        }
    }
    println!("FLOW_KEYED_ACCEPTANCE books={scale} pairs={} errors={errors}",
             6*REPEATS);
    assert_eq!(errors,0);
    pool.close().await;
}
