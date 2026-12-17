//! Real PostgreSQL contention and reconnect evidence for the synthetic HLL path.
use super::{apply_group, receipt_count, seed, snapshot, Fixture, BOOKS};
use sqlx::{Connection, PgConnection};
use std::io::Write;
use std::time::{Duration, Instant};

async fn worker(f: &Fixture, schema: &str) -> PgConnection {
    let mut conn = f.flow_next_owner().await;
    sqlx::query("SELECT set_config('search_path',$1,false)")
        .bind(schema)
        .execute(&mut conn)
        .await
        .unwrap();
    let actual: String = sqlx::query_scalar("SELECT current_schema()::text")
        .fetch_one(&mut conn)
        .await
        .unwrap();
    assert_eq!(actual, schema);
    for statement in [
        "SET synchronous_commit=on",
        "SET lock_timeout='15s'",
        "SET statement_timeout='20s'",
    ] {
        sqlx::query(sqlx::AssertSqlSafe(statement))
            .execute(&mut conn)
            .await
            .unwrap();
    }
    conn
}

async fn pid(conn: &mut PgConnection) -> i32 {
    sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(conn)
        .await
        .unwrap()
}

async fn run_contention(
    f: &Fixture,
    schema: &str,
    conn: &mut PgConnection,
    expected: &[(i64, i64, Vec<u8>)],
    commit_first: bool,
) {
    seed(conn).await;
    let mut first = worker(f, schema).await;
    let mut second = worker(f, schema).await;
    let first_pid = pid(&mut first).await;
    let second_pid = pid(&mut second).await;
    assert_ne!(first_pid, second_pid);

    // Hold the first aggregate row until both independent workers are
    // demonstrably waiting on PostgreSQL locks. A shared receipt can block
    // one worker behind the other, so either acquisition order is valid.
    let mut gate = conn.begin().await.unwrap();
    let held: i64 =
        sqlx::query_scalar("SELECT book_id FROM reach_update_sketch WHERE book_id=1 FOR UPDATE")
            .fetch_one(&mut *gate)
            .await
            .unwrap();
    assert_eq!(held, 1);
    let release = async {
        let start = Instant::now();
        loop {
            let both_waiting: bool = sqlx::query_scalar(
                "SELECT cardinality(pg_blocking_pids($1))>0
                    AND cardinality(pg_blocking_pids($2))>0",
            )
            .bind(first_pid)
            .bind(second_pid)
            .fetch_one(&mut *gate)
            .await
            .unwrap();
            if both_waiting {
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(8));
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        gate.commit().await.unwrap();
    };
    let (a, b, ()) = tokio::join!(
        apply_group(&mut first, &[1, 2], false, commit_first),
        apply_group(&mut second, &[2, 3], false, true),
        release,
    );
    assert_eq!(a.2, BOOKS as u64);
    assert_eq!(b.2, BOOKS as u64);
    assert_eq!(receipt_count(conn).await, if commit_first { 3 } else { 2 });
    if commit_first {
        assert_eq!(snapshot(conn).await, expected);
    }
    first.close().await.unwrap();
    second.close().await.unwrap();

    // A new physical session has no in-memory state from either worker.
    // Retry every receipt, including rolled-back and already committed work.
    let mut reopened = worker(f, schema).await;
    let retry = apply_group(&mut reopened, &[1, 2, 3], false, true).await;
    assert_eq!(
        retry,
        if commit_first { (0, 0, 0) } else { (0, 0, 256) }
    );
    assert_eq!(snapshot(&mut reopened).await, expected);
    assert_eq!(receipt_count(&mut reopened).await, 3);
    assert_eq!(
        apply_group(&mut reopened, &[1, 2, 3], false, true).await,
        (0, 0, 0)
    );
    assert_eq!(snapshot(&mut reopened).await, expected);
    reopened.close().await.unwrap();
}

pub(super) async fn compare_concurrent(
    f: &Fixture,
    schema: &str,
    conn: &mut PgConnection,
    expected: &[(i64, i64, Vec<u8>)],
) {
    run_contention(f, schema, conn, expected, true).await;
    run_contention(f, schema, conn, expected, false).await;
    std::io::stdout()
        .lock()
        .write_all(
            b"FLOW_HLL_CONCURRENCY_OK workers=2 scenarios=2 observed_lock_contention=true overlapping_receipts=true rollback=true reconnect=true exact_parity=true byte_parity=true\n",
        )
        .unwrap();
}
