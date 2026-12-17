//! Bounded real PostgreSQL discovery under catalog growth and two replicas.
use super::*;
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};
use tor_books::repositories::postgres::PaidOpeningPlanOutcome;

const CONFIGURED: i64 = 1025;
const UNCONFIGURED: i64 = 4096;
const PAGE: usize = 32;

async fn seed_books(pool: &PgPool, owner: i64, count: i64, visibility: &str) -> Vec<i64> {
    let mut ids: Vec<i64> = sqlx::query_scalar(
        "INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id)
         SELECT 'ci:opening-scale:' || gen_random_uuid()::text,'ru','Opening scale',$3,$1
           FROM generate_series(1::bigint,$2)
         RETURNING id",
    )
    .bind(owner)
    .bind(count)
    .bind(visibility)
    .fetch_all(pool)
    .await
    .unwrap();
    ids.sort_unstable();
    assert_eq!(ids.len(), usize::try_from(count).unwrap());
    ids
}

async fn seed_settings(pool: &PgPool, owner: i64, ids: &[i64]) {
    // Bulk fixture setup only. The actual planner, locks and due preparation
    // are the production services; no slots, authorization or cap are seeded.
    let result = sqlx::query(
        "INSERT INTO book_paid_opening_settings
         (book_id,owner_user_id,ownership_revision,revision,mode,cadence_enabled,
          chapters_per_slot,interval_days,moscow_minute,configured_cap)
         SELECT id,$1,1,1,
                CASE n%4 WHEN 1 THEN 'inherit' WHEN 2 THEN 'override' ELSE 'off' END,
                CASE WHEN n%4=2 THEN true END,
                CASE WHEN n%4=2 THEN 2 END,
                CASE WHEN n%4=2 THEN 1 END,
                CASE WHEN n%4=2 THEN 10 END,
                CASE WHEN n%4=2 THEN 3 END
           FROM unnest($2::bigint[]) WITH ORDINALITY AS fixture(id,n)",
    )
    .bind(owner)
    .bind(ids)
    .execute(pool)
    .await
    .unwrap();
    assert_eq!(result.rows_affected(), u64::try_from(CONFIGURED).unwrap());
}

struct Sweep {
    slots: BTreeMap<i64, PreparedPaidOpeningSlot>,
    elapsed: Duration,
    page_micros: Vec<u128>,
}

async fn sweep(service: &PgAuthoring, start: i64, ids: &[i64]) -> Sweep {
    let began = Instant::now();
    let mut cursor = start;
    let mut slots = BTreeMap::new();
    let mut page_micros = Vec::new();
    for expected in ids.chunks(PAGE) {
        let began_page = Instant::now();
        let page = tokio::time::timeout(
            Duration::from_secs(45),
            service.plan_paid_opening_page(cursor),
        )
        .await
        .expect("one planning page must fit its configured runtime budget")
        .unwrap();
        page_micros.push(began_page.elapsed().as_micros());
        assert_eq!(
            page.entries.iter().map(|e| e.book_id).collect::<Vec<_>>(),
            expected
        );
        for entry in page.entries {
            match entry.outcome {
                PaidOpeningPlanOutcome::Prepared(slot) => {
                    assert_eq!(slot.book_id, entry.book_id);
                    assert_eq!(slot.planned_chapters, 2);
                    assert!(slots.insert(entry.book_id, slot).is_none());
                }
                PaidOpeningPlanOutcome::Skipped => {}
                PaidOpeningPlanOutcome::Failed(error) => {
                    panic!("planner failed for fixture {}: {error:?}", entry.book_id);
                }
            }
        }
        let next = if expected.len() == PAGE {
            *expected.last().unwrap()
        } else {
            0
        };
        assert_eq!(page.next_after, next);
        cursor = next;
    }
    assert_eq!(cursor, 0);
    page_micros.sort_unstable();
    Sweep {
        slots,
        elapsed: began.elapsed(),
        page_micros,
    }
}

fn report(name: &str, scan: &Sweep) {
    let n = scan.page_micros.len();
    let p95 = (n * 95).div_ceil(100) - 1;
    println!(
        "DROP_U_PLANNER_SCALE phase={name} pages={n} prepared={} elapsed_ms={} p50_us={} p95_us={} max_us={}",
        scan.slots.len(),
        scan.elapsed.as_millis(),
        scan.page_micros[n / 2],
        scan.page_micros[p95],
        scan.page_micros[n - 1],
    );
}

async fn assert_durable(pool: &PgPool, ids: &[i64], active: i64) {
    let state: (i64, i64, i64, i64, i64, i64, i64) = sqlx::query_as(
        "SELECT
           (SELECT count(*) FROM book_paid_opening_authorizations WHERE book_id=ANY($1)),
           (SELECT count(*) FROM book_paid_free_opening_slots WHERE book_id=ANY($1)),
           (SELECT count(*) FROM book_paid_free_opening_slots WHERE book_id=ANY($1)
             AND verified_chapters=0 AND claim_epoch=0 AND planned_chapters=2
             AND closed_at IS NULL AND policy_invalidated_at IS NULL),
           (SELECT count(*) FROM book_paid_opening_execution_caps WHERE book_id=ANY($1)),
           (SELECT count(*) FROM book_paid_opening_execution_caps WHERE book_id=ANY($1)
             AND remaining_openings=3),
           (SELECT count(*) FROM chapter_tariff_transition_receipts WHERE book_id=ANY($1)),
           (SELECT count(*) FROM chapters WHERE book_id=ANY($1))",
    )
    .bind(ids)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(state, (active, active, active, active, active, 0, 0));
}

async fn retire(pool: &PgPool, ids: &[i64]) {
    // Retire only the isolated test rows so later global claim tests do not
    // see them. Preserve the measured authorization/cap/occurrence history.
    let mut tx = pool.begin().await.unwrap();
    sqlx::query(
        "UPDATE book_paid_opening_settings SET mode='off',revision=revision+1,
           cadence_enabled=NULL,chapters_per_slot=NULL,interval_days=NULL,
           moscow_minute=NULL,configured_cap=NULL WHERE book_id=ANY($1)",
    )
    .bind(ids)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE book_paid_free_opening_slots SET policy_invalidated_at=clock_timestamp()
         WHERE book_id=ANY($1) AND closed_at IS NULL AND policy_invalidated_at IS NULL",
    )
    .bind(ids)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL"]
async fn enot_opening_planner_scale_two_sweeps_recover_busy_books_without_refill() {
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    assert!(url.starts_with("postgresql://tor_app:") && url.ends_with("@127.0.0.1:5432/tor_ci"));
    assert_eq!(std::env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
    let pool = PgPool::connect(&url).await.unwrap();
    let service = PgAuthoring::new(pool.clone());
    let (owner, digest) = actor(&pool).await;
    let start = book(&pool, owner).await;
    let unconfigured = seed_books(&pool, owner, UNCONFIGURED, "draft").await;
    let ids = seed_books(&pool, owner, CONFIGURED, "public").await;
    assert!(start < unconfigured[0] && *unconfigured.last().unwrap() < ids[0]);
    seed_settings(&pool, owner, &ids).await;
    let cadence = PaidOpeningCadence {
        enabled: true,
        chapters_per_slot: 2,
        interval_days: 1,
        moscow_minute: 10,
        configured_cap: 3,
    };
    assert_eq!(
        service
            .save_paid_opening_account_default(&digest, 0, cadence)
            .await,
        Ok(1)
    );
    let active: Vec<i64> = ids
        .iter()
        .enumerate()
        .filter_map(|(i, id)| (i % 4 < 2).then_some(*id))
        .collect();
    let held = [ids[0], ids[32], *ids.last().unwrap()];
    let mut blocker = pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM books WHERE id=ANY($1) ORDER BY id FOR UPDATE")
        .bind(held.as_slice())
        .fetch_all(&mut *blocker)
        .await
        .unwrap();
    let first = sweep(&service, start, &ids).await;
    report("held", &first);
    let expected: Vec<i64> = active
        .iter()
        .copied()
        .filter(|id| !held.contains(id))
        .collect();
    assert_eq!(first.slots.keys().copied().collect::<Vec<_>>(), expected);
    assert_durable(&pool, &ids, i64::try_from(expected.len()).unwrap()).await;
    blocker.rollback().await.unwrap();

    let other = PgAuthoring::new(pool.clone());
    let (left, right) = tokio::join!(sweep(&service, start, &ids), sweep(&other, start, &ids));
    report("replica_a", &left);
    report("replica_b", &right);
    let mut union = left.slots;
    for (id, slot) in right.slots {
        if let Some(previous) = union.insert(id, slot) {
            assert_eq!(previous, slot);
        }
    }
    assert_eq!(union.keys().copied().collect::<Vec<_>>(), active);
    for (id, slot) in first.slots {
        assert_eq!(union.get(&id), Some(&slot));
    }
    assert_durable(&pool, &ids, i64::try_from(active.len()).unwrap()).await;
    assert_durable(&pool, &unconfigured, 0).await;
    retire(&pool, &ids).await;
    println!("DROP_U_TARIFF_PLANNER_SCALE_REPLICAS_OK");
}
