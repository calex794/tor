//! Opt-in real-clock, logged journal soak. No historical expiry injection,
//! manual vacuum or production configuration changes in this phase.
use super::*;
use std::time::Duration;
use tokio::time::{interval, Instant, MissedTickBehavior};

const FIRST: i64 = 50_000;
const SECONDS: u64 = 1860;

async fn issue_now(conn: &mut PgConnection, page: i64) {
    let mut tx = conn.begin().await.unwrap();
    sqlx::query(
        "WITH t AS MATERIALIZED (SELECT clock_timestamp() AS ts)
         INSERT INTO fn_page(id,cards,issued_at,expires_at)
         SELECT $1,65,ts,ts+interval '15 minutes' FROM t",
    )
    .bind(page)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("INSERT INTO fn_count(page,slot) SELECT $1,s FROM generate_series(0,64) s")
        .bind(page)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
}

async fn reclaim(conn: &mut PgConnection) {
    let expired: Vec<i64> = sqlx::query_scalar(
        "SELECT id FROM fn_page WHERE id>=$1 AND NOT closed
         AND expires_at<=clock_timestamp() ORDER BY expires_at,id LIMIT 16",
    )
    .bind(FIRST)
    .fetch_all(&mut *conn)
    .await
    .unwrap();
    for page in expired {
        assert!(close_expired(conn, page).await);
    }
    let mut tx = conn.begin().await.unwrap();
    let removed = reap(&mut tx, 16).await;
    assert!(removed.iter().all(|&page| page >= FIRST));
    tx.commit().await.unwrap();
}

async fn sample(conn: &mut PgConnection, seconds: u64, initial_lsn: &str) -> i64 {
    let (vacuum, live, dead): (i64, i64, i64) = sqlx::query_as(
        "SELECT autovacuum_count,n_live_tup,n_dead_tup FROM pg_stat_all_tables
         WHERE schemaname=current_schema() AND relname='fn_count'",
    )
    .fetch_one(&mut *conn)
    .await
    .unwrap();
    let wal: i64 = sqlx::query_scalar(
        "SELECT pg_wal_lsn_diff(pg_current_wal_insert_lsn(),$1::text::pg_lsn)::bigint",
    )
    .bind(initial_lsn)
    .fetch_one(&mut *conn)
    .await
    .unwrap();
    let pages: i64 = sqlx::query_scalar("SELECT count(*) FROM fn_page WHERE id>=$1")
        .bind(FIRST)
        .fetch_one(&mut *conn)
        .await
        .unwrap();
    let bytes = physical(conn).await;
    evidence(&format!(
        "FLOW_NEXT_REAL_TTL_SAMPLE seconds={seconds} retained_pages={pages} bytes={bytes} count_autovacuum={vacuum} estimated_live={live} estimated_dead={dead} cluster_wal_delta_bytes={wal}"
    ));
    vacuum
}

pub(super) async fn compare(schema: &str) {
    let mut writer = recovery::app(schema).await;
    let mut cleaner = recovery::app(schema).await;
    let baseline = total(&mut cleaner).await;
    let autovacuum: String = sqlx::query_scalar("SHOW autovacuum")
        .fetch_one(&mut cleaner)
        .await
        .unwrap();
    assert_eq!(autovacuum, "on");
    let lsn: String = sqlx::query_scalar("SELECT pg_current_wal_insert_lsn()::text")
        .fetch_one(&mut cleaner)
        .await
        .unwrap();
    let vacuum_before = sample(&mut cleaner, 0, &lsn).await;
    let start = Instant::now();
    let stop = start + Duration::from_secs(SECONDS);
    let (issued, ()) = tokio::join!(
        async {
            let mut tick = interval(Duration::from_secs(1));
            tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
            let mut issued = 0_i64;
            loop {
                tick.tick().await;
                if Instant::now() >= stop {
                    break;
                }
                let page = FIRST + issued;
                issue_now(&mut writer, page).await;
                let flags = [1_u128, 1, 0];
                assert_eq!(
                    append(&mut writer, page, 1, flags, 1).await,
                    Ack::Stored(flags)
                );
                let mut tx = writer.begin().await.unwrap();
                assert!(project(&mut tx, page).await);
                tx.commit().await.unwrap();
                issued += 1;
            }
            issued
        },
        async {
            let mut tick = interval(Duration::from_secs(1));
            tick.set_missed_tick_behavior(MissedTickBehavior::Skip);
            let mut next_sample = 60;
            loop {
                tick.tick().await;
                if Instant::now() >= stop {
                    break;
                }
                reclaim(&mut cleaner).await;
                let elapsed = start.elapsed().as_secs();
                if elapsed >= next_sample {
                    sample(&mut cleaner, elapsed, &lsn).await;
                    next_sample += 60;
                }
            }
        }
    );
    reclaim(&mut cleaner).await;
    let vacuum_after = sample(&mut cleaner, start.elapsed().as_secs(), &lsn).await;
    assert!(
        issued >= 1700,
        "soak did not sustain the minimum issue rate"
    );
    assert!(
        vacuum_after > vacuum_before,
        "no automatic count-table vacuum observed"
    );
    let final_total = total(&mut cleaner).await;
    let (retained, closed): (i64, i64) =
        sqlx::query_as("SELECT count(*),count(*) FILTER (WHERE closed) FROM fn_page WHERE id>=$1")
            .bind(FIRST)
            .fetch_one(&mut cleaner)
            .await
            .unwrap();
    let reaped = issued - retained;
    assert!(reaped > 0);
    assert_eq!(
        final_total,
        (
            baseline.0 + reaped * 65,
            baseline.1 + reaped,
            baseline.2 + reaped,
            baseline.3,
            baseline.4 + reaped * 64,
        )
    );
    let live: (i64, i64, i64, i64, i64) = sqlx::query_as(
        "SELECT coalesce(sum(opportunities),0),coalesce(sum(rendered),0),
         coalesce(sum(viewed),0),coalesce(sum(clicked),0),coalesce(sum(unseen),0)
         FROM fn_count WHERE page>=$1",
    )
    .bind(FIRST)
    .fetch_one(&mut cleaner)
    .await
    .unwrap();
    assert_eq!(live, (retained * 65, retained, retained, 0, closed * 64));
    let pending: i64 =
        sqlx::query_scalar("SELECT count(*) FROM fn_batch WHERE page>=$1 AND NOT applied")
            .bind(FIRST)
            .fetch_one(&mut cleaner)
            .await
            .unwrap();
    assert_eq!(pending, 0);
    let overdue: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM fn_page WHERE id>=$1
         AND expires_at<=clock_timestamp()-interval '40 seconds'",
    )
    .bind(FIRST)
    .fetch_one(&mut cleaner)
    .await
    .unwrap();
    assert_eq!(overdue, 0);
    evidence(&format!(
        "FLOW_NEXT_REAL_TTL_COUNTS_OK issued={issued} reaped={reaped} retained={retained} pending={pending} overdue={overdue} autovacuum_delta={}",
        vacuum_after - vacuum_before
    ));
    writer.close().await.unwrap();
    cleaner.close().await.unwrap();
}
