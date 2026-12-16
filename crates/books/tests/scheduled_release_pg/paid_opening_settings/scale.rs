//! Real keyset sweep across a sparse 100k-book disposable catalog.
use super::*;
use std::{
    io::Write,
    time::{Duration, Instant},
};
use tor_books::repositories::postgres::PaidOpeningPlanOutcome;

const CATALOG: i64 = 100_000;
const SETTINGS: i64 = 1_024;
const PAGE: usize = 32;
const READY_PAGE: usize = 256;

async fn seed(pool: &PgPool, owner: i64, prefix: &str) -> i64 {
    let mut tx = pool.begin().await.unwrap();
    let boundary: i64 = sqlx::query_scalar("SELECT coalesce(max(id),0) FROM books")
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    let inserted = sqlx::query(
        "INSERT INTO books(id,source_identity,target_language,title,visibility,owner_user_id)
         SELECT $1::bigint+n,$2||n::text,'ru','Opening scale witness',
                CASE WHEN n<=$3 THEN 'public' ELSE 'draft' END,$4
         FROM generate_series(1,$5::bigint) n",
    )
    .bind(boundary)
    .bind(prefix)
    .bind(SETTINGS)
    .bind(owner)
    .bind(CATALOG)
    .execute(&mut *tx)
    .await
    .unwrap();
    assert_eq!(inserted.rows_affected(), u64::try_from(CATALOG).unwrap());
    let configured = sqlx::query(
        "INSERT INTO book_paid_opening_settings
             (book_id,owner_user_id,ownership_revision,revision,mode)
         SELECT $1::bigint+n,$2,1,1,'off' FROM generate_series(1,$3::bigint) n",
    )
    .bind(boundary)
    .bind(owner)
    .bind(SETTINGS)
    .execute(&mut *tx)
    .await
    .unwrap();
    assert_eq!(configured.rows_affected(), u64::try_from(SETTINGS).unwrap());
    tx.commit().await.unwrap();
    boundary
}

async fn enable(service: &PgAuthoring, digest: &[u8; 32], active: &[i64; 4]) {
    for &id in active {
        assert_eq!(
            service
                .save_paid_opening_book_settings(
                    digest,
                    id,
                    (1, 1),
                    PaidOpeningWrite::Override(PaidOpeningCadence {
                        enabled: true,
                        chapters_per_slot: 2,
                        interval_days: 1,
                        moscow_minute: 10,
                        configured_cap: 3,
                    }),
                )
                .await,
            Ok(2)
        );
    }
}

async fn sweep(
    pool: &PgPool,
    service: &PgAuthoring,
    boundary: i64,
    active: &[i64; 4],
) -> Vec<u128> {
    let mut locked = pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM books WHERE id=$1 FOR UPDATE")
        .bind(active[0])
        .fetch_one(&mut *locked)
        .await
        .unwrap();
    let mut times = Vec::new();
    let mut after = boundary;
    let mut visited = 0_i64;
    let mut prepared = Vec::new();
    loop {
        let start = Instant::now();
        let page = tokio::time::timeout(
            Duration::from_secs(45),
            service.plan_paid_opening_page(after),
        )
        .await
        .expect("one page must fit the current runtime planning budget")
        .unwrap();
        times.push(start.elapsed().as_millis());
        assert!(page.entries.len() <= PAGE);
        for entry in &page.entries {
            visited += 1;
            assert_eq!(entry.book_id, boundary + visited);
            if active[1..].contains(&entry.book_id) {
                let PaidOpeningPlanOutcome::Prepared(slot) = entry.outcome else {
                    panic!("eligible tail must not be starved");
                };
                prepared.push(slot);
            } else {
                assert_eq!(entry.outcome, PaidOpeningPlanOutcome::Skipped);
            }
        }
        assert!(visited <= SETTINGS);
        if page.next_after == 0 {
            break;
        }
        assert_eq!(page.next_after, boundary + visited);
        assert!(page.next_after > after);
        after = page.next_after;
    }
    assert_eq!(visited, SETTINGS);
    assert_eq!(times.len(), 33);
    assert_eq!(prepared.len(), 3);
    locked.rollback().await.unwrap();

    let replay = service.plan_paid_opening_page(boundary).await.unwrap();
    let PaidOpeningPlanOutcome::Prepared(recovered) = replay.entries[0].outcome else {
        panic!("previously busy book must be reconsidered");
    };
    assert_eq!(recovered.book_id, active[0]);
    assert_eq!(
        replay.entries[31].outcome,
        PaidOpeningPlanOutcome::Prepared(prepared[0])
    );
    for &id in active {
        let state: (i64, i32, i64) = sqlx::query_as(
            "SELECT count(*) OVER (),remaining_openings,
               (SELECT count(*) FROM chapter_tariff_transition_receipts WHERE book_id=$1)
             FROM book_paid_opening_execution_caps WHERE book_id=$1",
        )
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap();
        assert_eq!(state, (1, 3, 0));
        let slots: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM book_paid_free_opening_slots WHERE book_id=$1",
        )
        .bind(id)
        .fetch_one(pool)
        .await
        .unwrap();
        assert_eq!(slots, 1);
    }
    let effects: (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT
           (SELECT count(*) FROM book_paid_opening_authorizations WHERE book_id>$1 AND book_id<=$2),
           (SELECT count(*) FROM book_paid_free_opening_slots WHERE book_id>$1 AND book_id<=$2),
           (SELECT count(*) FROM book_paid_opening_execution_caps WHERE book_id>$1 AND book_id<=$2),
           (SELECT count(*) FROM chapter_tariff_transition_receipts WHERE book_id>$1 AND book_id<=$2)",
    )
    .bind(boundary)
    .bind(boundary + CATALOG)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(effects, (4, 4, 4, 0));
    times
}

type SlotSnapshot = (i64, i64, i64, i32, i32, i64, i32);

async fn snapshot(pool: &PgPool, active: &[i64; 4]) -> Vec<SlotSnapshot> {
    sqlx::query_as(
        "SELECT s.book_id,s.policy_revision,extract(epoch FROM s.target_at)::bigint,
                s.planned_chapters,s.verified_chapters,s.claim_epoch,c.remaining_openings
         FROM book_paid_free_opening_slots s
         JOIN book_paid_opening_execution_caps c ON c.book_id=s.book_id
         WHERE s.book_id=ANY($1)
         ORDER BY s.book_id,s.policy_revision,s.target_at",
    )
    .bind(active.as_slice())
    .fetch_all(pool)
    .await
    .unwrap()
}

// Compare identical already-planned state, not cold preparation versus replay.
// Alternate order so one implementation does not always get the warmer cache.
async fn warm_sweep(
    service: &PgAuthoring,
    boundary: i64,
    active: &[i64; 4],
    ready: bool,
) -> (usize, u128) {
    let started = Instant::now();
    let mut after = boundary;
    let mut visited = 0_i64;
    let mut pages = 0;
    let mut prepared = 0;
    loop {
        let page = tokio::time::timeout(Duration::from_secs(45), async {
            if ready {
                service.plan_ready_paid_opening_page(after).await
            } else {
                service.plan_paid_opening_page(after).await
            }
        })
        .await
        .expect("warm page must fit planning budget")
        .unwrap();
        pages += 1;
        assert!(page.entries.len() <= if ready { READY_PAGE } else { PAGE });
        for entry in &page.entries {
            visited += 1;
            assert_eq!(entry.book_id, boundary + visited);
            match entry.outcome {
                PaidOpeningPlanOutcome::Prepared(slot) if !ready => {
                    assert!(active.contains(&entry.book_id));
                    assert_eq!(slot.book_id, entry.book_id);
                    prepared += 1;
                }
                PaidOpeningPlanOutcome::Skipped => {
                    assert!(ready || !active.contains(&entry.book_id));
                }
                _ => panic!("unexpected warm-sweep outcome: {:?}", entry.outcome),
            }
        }
        assert!(visited <= SETTINGS);
        if page.next_after == 0 {
            break;
        }
        assert_eq!(page.next_after, boundary + visited);
        assert!(page.next_after > after);
        after = page.next_after;
    }
    assert_eq!(visited, SETTINGS);
    assert_eq!(pages, if ready { 5 } else { 33 });
    assert_eq!(prepared, if ready { 0 } else { 4 });
    (pages, started.elapsed().as_micros())
}

async fn compare_replay(pool: &PgPool, service: &PgAuthoring, boundary: i64, active: &[i64; 4]) {
    let before = snapshot(pool, active).await;
    assert_eq!(before.len(), 4);
    let mut old = Vec::new();
    let mut new = Vec::new();
    for ready in [false, true, true, false] {
        let (_, elapsed) = warm_sweep(service, boundary, active, ready).await;
        assert_eq!(snapshot(pool, active).await, before);
        if ready {
            new.push(elapsed);
        } else {
            old.push(elapsed);
        }
    }
    let effects: (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT
           (SELECT count(*) FROM book_paid_opening_authorizations WHERE book_id>$1 AND book_id<=$2),
           (SELECT count(*) FROM book_paid_free_opening_slots WHERE book_id>$1 AND book_id<=$2),
           (SELECT count(*) FROM book_paid_opening_execution_caps WHERE book_id>$1 AND book_id<=$2),
           (SELECT count(*) FROM chapter_tariff_transition_receipts WHERE book_id>$1 AND book_id<=$2)",
    )
    .bind(boundary)
    .bind(boundary + CATALOG)
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(effects, (4, 4, 4, 0));
    writeln!(
        std::io::stdout().lock(),
        "DROP_U_TARIFF_PLANNER_AB_OK catalog={CATALOG} settings={SETTINGS} baseline_pages=33 ready_pages=5 baseline_us={old:?} ready_us={new:?}"
    )
    .unwrap();
}

async fn retire(
    pool: &PgPool,
    service: &PgAuthoring,
    digest: &[u8; 32],
    owner: i64,
    prefix: &str,
    active: &[i64; 4],
) {
    for &id in active {
        assert_eq!(
            service
                .save_paid_opening_book_settings(digest, id, (1, 2), PaidOpeningWrite::Off)
                .await,
            Ok(3)
        );
    }
    let mut tx = pool.begin().await.unwrap();
    sqlx::query(
        "UPDATE book_paid_free_opening_slots SET policy_invalidated_at=clock_timestamp()
         WHERE book_id=ANY($1) AND closed_at IS NULL AND policy_invalidated_at IS NULL",
    )
    .bind(active.as_slice())
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("UPDATE books SET visibility='draft' WHERE id=ANY($1) AND owner_user_id=$2")
        .bind(active.as_slice())
        .bind(owner)
        .execute(&mut *tx)
        .await
        .unwrap();
    // Preserve RESTRICT-protected ownership history. The final disposable
    // service is destroyed by CI, not by a physical Book deletion path.
    let retained: (i64, i64, i64) = sqlx::query_as(
        "SELECT
           (SELECT count(*) FROM books WHERE owner_user_id=$1 AND source_identity LIKE $2),
           (SELECT count(*) FROM book_members m JOIN books b ON b.id=m.book_id
            WHERE b.owner_user_id=$1 AND b.source_identity LIKE $2
              AND m.user_id=$1 AND m.role='owner'),
           (SELECT count(*) FROM book_paid_opening_settings s JOIN books b ON b.id=s.book_id
            WHERE b.owner_user_id=$1 AND b.source_identity LIKE $2 AND s.mode='off')",
    )
    .bind(owner)
    .bind(format!("{prefix}%"))
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    assert_eq!(retained, (CATALOG, CATALOG, SETTINGS));
    let live: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM book_paid_free_opening_slots
         WHERE book_id=ANY($1) AND closed_at IS NULL AND policy_invalidated_at IS NULL",
    )
    .bind(active.as_slice())
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    assert_eq!(live, 0);
    tx.commit().await.unwrap();
}

#[tokio::test]
#[ignore = "requires disposable tor_ci PostgreSQL"]
async fn enot_opening_scale_sweep_sparse_catalog_and_busy_frontier() {
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    assert_eq!(url, "postgresql://tor_app:tor-ci-app@127.0.0.1:5432/tor_ci");
    assert_eq!(std::env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
    assert_eq!(
        std::env::var("TOR_CI_DROP_U_SCALE_FINAL").as_deref(),
        Ok("1")
    );
    let pool = PgPool::connect(&url).await.unwrap();
    let identity: (String, String) = sqlx::query_as("SELECT current_database(), current_user")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(identity, ("tor_ci".to_owned(), "tor_app".to_owned()));
    let service = PgAuthoring::new(pool.clone());
    let (owner, digest) = actor(&pool).await;
    let prefix = format!("ci:drop-u-scale:{owner}:");
    let boundary = seed(&pool, owner, &prefix).await;
    let active = [
        boundary + 1,
        boundary + 32,
        boundary + 512,
        boundary + SETTINGS,
    ];
    enable(&service, &digest, &active).await;
    let started = Instant::now();
    let mut times = sweep(&pool, &service, boundary, &active).await;
    let elapsed = started.elapsed().as_millis();
    times.sort_unstable();
    compare_replay(&pool, &service, boundary, &active).await;
    retire(&pool, &service, &digest, owner, &prefix, &active).await;
    writeln!(
        std::io::stdout().lock(),
        "DROP_U_TARIFF_PLANNER_SCALE_OK catalog={CATALOG} settings={SETTINGS} pages={} sweep_ms={elapsed} p50_ms={} max_ms={}",
        times.len(),
        times[times.len() / 2],
        times.last().unwrap()
    )
    .unwrap();
}
