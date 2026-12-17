//! Opt-in million-book planner witness on disposable PostgreSQL only.
use super::*;
use std::{
    io::Write,
    time::{Duration, Instant},
};
use tor_books::repositories::postgres::PaidOpeningPlanOutcome;

const CATALOG: i64 = 1_000_000;
const SETTINGS: i64 = 10_240;
const ACTIVE: usize = 256;

async fn seed(pool: &PgPool, owner: i64, prefix: &str) -> i64 {
    let mut tx = pool.begin().await.unwrap();
    let boundary: i64 = sqlx::query_scalar("SELECT coalesce(max(id),0) FROM books")
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    let books = sqlx::query(
        "INSERT INTO books(id,source_identity,target_language,title,visibility,owner_user_id)
         SELECT $1::bigint+n,$2||n::text,'ru','Opening million witness','public',$3
         FROM generate_series(1,$4::bigint) n",
    )
    .bind(boundary)
    .bind(prefix)
    .bind(owner)
    .bind(CATALOG)
    .execute(&mut *tx)
    .await
    .unwrap();
    assert_eq!(books.rows_affected(), u64::try_from(CATALOG).unwrap());
    let settings = sqlx::query(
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
    assert_eq!(settings.rows_affected(), u64::try_from(SETTINGS).unwrap());
    tx.commit().await.unwrap();
    boundary
}

struct Sweep {
    prepared: Vec<i64>,
    pages: usize,
    elapsed_us: u128,
}

async fn sweep(service: &PgAuthoring, boundary: i64, ready: bool) -> Sweep {
    let started = Instant::now();
    let mut after = boundary;
    let mut visited = 0_i64;
    let mut pages = 0;
    let mut prepared = Vec::new();
    loop {
        let page = tokio::time::timeout(Duration::from_secs(45), async {
            if ready {
                service.plan_ready_paid_opening_page(after).await
            } else {
                service.plan_paid_opening_page(after).await
            }
        })
        .await
        .expect("planner page exceeded runtime budget")
        .unwrap();
        pages += 1;
        assert!(page.entries.len() <= if ready { 256 } else { 32 });
        let mut prepared_here = 0;
        for entry in &page.entries {
            visited += 1;
            assert_eq!(entry.book_id, boundary + visited);
            match entry.outcome {
                PaidOpeningPlanOutcome::Prepared(slot) => {
                    assert_eq!(slot.book_id, entry.book_id);
                    prepared.push(entry.book_id);
                    prepared_here += 1;
                }
                PaidOpeningPlanOutcome::Skipped => {}
                PaidOpeningPlanOutcome::Failed(error) => {
                    panic!("book {} failed: {error:?}", entry.book_id);
                }
            }
        }
        assert!(prepared_here <= 32);
        assert!(visited <= SETTINGS);
        if page.next_after == 0 {
            break;
        }
        assert_eq!(page.next_after, boundary + visited);
        assert!(page.next_after > after);
        after = page.next_after;
    }
    assert_eq!(visited, SETTINGS);
    Sweep {
        prepared,
        pages,
        elapsed_us: started.elapsed().as_micros(),
    }
}

type Snapshot = (i64, i64, i64, i32, i32, i64, i32);

async fn snapshot(pool: &PgPool, active: &[i64]) -> Vec<Snapshot> {
    sqlx::query_as(
        "SELECT s.book_id,s.policy_revision,extract(epoch FROM s.target_at)::bigint,
                s.planned_chapters,s.verified_chapters,s.claim_epoch,c.remaining_openings
         FROM book_paid_free_opening_slots s
         JOIN book_paid_opening_execution_caps c ON c.book_id=s.book_id
         WHERE s.book_id=ANY($1)
         ORDER BY s.book_id,s.policy_revision,s.target_at",
    )
    .bind(active)
    .fetch_all(pool)
    .await
    .unwrap()
}

async fn effects(pool: &PgPool, boundary: i64) -> (i64, i64, i64, i64) {
    sqlx::query_as(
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
    .unwrap()
}

async fn probe(pool: &PgPool) -> (i64, String) {
    sqlx::query_as(
        "SELECT pg_database_size(current_database()),
                pg_current_wal_insert_lsn()::text",
    )
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn wal_bytes(pool: &PgPool, start: &str, end: &str) -> i64 {
    sqlx::query_scalar("SELECT pg_wal_lsn_diff($2::text::pg_lsn,$1::text::pg_lsn)::bigint")
        .bind(start)
        .bind(end)
        .fetch_one(pool)
        .await
        .unwrap()
}

#[tokio::test]
#[ignore = "requires final opt-in million-book disposable tor_ci PostgreSQL"]
async fn enot_opening_scale_million_catalog_and_dense_ready_frontier() {
    let url = std::env::var("TEST_DATABASE_URL").unwrap();
    assert_eq!(url, "postgresql://tor_app:tor-ci-app@127.0.0.1:5432/tor_ci");
    assert_eq!(std::env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
    assert_eq!(
        std::env::var("TOR_CI_DROP_U_SCALE_MILLION").as_deref(),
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
    let prefix = format!("ci:drop-u-million:{owner}:");
    let before_seed = probe(&pool).await;
    let seed_started = Instant::now();
    let boundary = seed(&pool, owner, &prefix).await;
    let seed_ms = seed_started.elapsed().as_millis();
    let after_seed = probe(&pool).await;
    let active: Vec<i64> = (1..=128)
        .chain(SETTINGS - 127..=SETTINGS)
        .map(|offset| boundary + offset)
        .collect();
    assert_eq!(active.len(), ACTIVE);
    for &id in &active {
        assert_eq!(
            service
                .save_paid_opening_book_settings(
                    &digest,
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

    let before_cold = probe(&pool).await;
    let mut held = pool.begin().await.unwrap();
    sqlx::query("SELECT id FROM books WHERE id=$1 FOR UPDATE")
        .bind(active[0])
        .fetch_one(&mut *held)
        .await
        .unwrap();
    let cold = sweep(&service, boundary, true).await;
    assert_eq!(cold.prepared.as_slice(), &active[1..]);
    assert!(cold.pages > 41);
    assert_eq!(effects(&pool, boundary).await, (255, 255, 255, 0));
    held.rollback().await.unwrap();

    let replay = service
        .plan_ready_paid_opening_page(boundary)
        .await
        .unwrap();
    let first = &replay.entries[0];
    assert_eq!(first.book_id, active[0]);
    let PaidOpeningPlanOutcome::Prepared(recovered) = first.outcome else {
        panic!("busy frontier was not recovered");
    };
    assert_eq!(recovered.book_id, active[0]);
    assert!(replay.entries[1..]
        .iter()
        .all(|entry| entry.outcome == PaidOpeningPlanOutcome::Skipped));
    assert_eq!(effects(&pool, boundary).await, (256, 256, 256, 0));
    let before = snapshot(&pool, &active).await;
    assert_eq!(before.len(), ACTIVE);
    assert!(before.iter().all(|row| row.4 == 0 && row.6 == 3));
    let after_cold = probe(&pool).await;

    let mut baseline_us = Vec::new();
    let mut ready_us = Vec::new();
    for ready in [false, true, true, false] {
        let pass = sweep(&service, boundary, ready).await;
        if ready {
            assert_eq!(pass.pages, 41);
            assert!(pass.prepared.is_empty());
            ready_us.push(pass.elapsed_us);
        } else {
            assert_eq!(pass.pages, 321);
            assert_eq!(pass.prepared, active);
            baseline_us.push(pass.elapsed_us);
        }
        assert_eq!(snapshot(&pool, &active).await, before);
        assert_eq!(effects(&pool, boundary).await, (256, 256, 256, 0));
    }
    let after_warm = probe(&pool).await;

    for &id in &active {
        assert_eq!(
            service
                .save_paid_opening_book_settings(&digest, id, (1, 2), PaidOpeningWrite::Off)
                .await,
            Ok(3)
        );
    }
    sqlx::query(
        "UPDATE book_paid_free_opening_slots SET policy_invalidated_at=clock_timestamp()
         WHERE book_id=ANY($1) AND closed_at IS NULL AND policy_invalidated_at IS NULL",
    )
    .bind(active.as_slice())
    .execute(&pool)
    .await
    .unwrap();
    let live: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM book_paid_free_opening_slots
         WHERE book_id>$1 AND book_id<=$2 AND closed_at IS NULL AND policy_invalidated_at IS NULL",
    )
    .bind(boundary)
    .bind(boundary + CATALOG)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(live, 0);
    let retained: (i64, i64, i64) = sqlx::query_as(
        "SELECT
           (SELECT count(*) FROM books WHERE id>$1 AND id<=$2 AND owner_user_id=$3),
           (SELECT count(*) FROM book_members WHERE book_id>$1 AND book_id<=$2
             AND user_id=$3 AND role='owner'),
           (SELECT count(*) FROM book_paid_opening_settings WHERE book_id>$1 AND book_id<=$2
             AND mode='off')",
    )
    .bind(boundary)
    .bind(boundary + CATALOG)
    .bind(owner)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(retained, (CATALOG, CATALOG, SETTINGS));
    assert_eq!(effects(&pool, boundary).await, (256, 256, 256, 0));

    let seed_wal = wal_bytes(&pool, &before_seed.1, &after_seed.1).await;
    let cold_wal = wal_bytes(&pool, &before_cold.1, &after_cold.1).await;
    let warm_wal = wal_bytes(&pool, &after_cold.1, &after_warm.1).await;
    let mut out = std::io::stdout().lock();
    writeln!(
        out,
        "DROP_U_TARIFF_MILLION_FRONTIER_OK catalog={CATALOG} settings={SETTINGS} active={ACTIVE} cold_pages={} cold_us={} recovered=1",
        cold.pages, cold.elapsed_us
    )
    .unwrap();
    writeln!(
        out,
        "DROP_U_TARIFF_MILLION_AB_OK baseline_pages=321 ready_pages=41 baseline_us={baseline_us:?} ready_us={ready_us:?}"
    )
    .unwrap();
    writeln!(
        out,
        "DROP_U_TARIFF_MILLION_RESOURCE_OK seed_ms={seed_ms} seed_database_delta_bytes={} seed_wal_bytes={seed_wal} cold_wal_bytes={cold_wal} warm_ab_wal_bytes={warm_wal}",
        after_seed.0 - before_seed.0
    )
    .unwrap();
}
