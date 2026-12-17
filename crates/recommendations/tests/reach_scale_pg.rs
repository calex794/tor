//! Synthetic p8 scale evidence. Never uses the runtime collector or real identities.
use sqlx::{postgres::PgPoolOptions, Connection, PgConnection};
use std::io::Write;
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use tokio::{sync::Barrier, task::JoinSet};
use tor_contracts::flow::reach_sketch::ReachSketch;

#[path = "support/current_analytics.rs"]
mod current_analytics;

const BATCH: i64 = 512;
const DOMAIN: u64 = 42;
const BUFFER_BUDGET: usize = 8 * 1024 * 1024;

fn mixed(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e3779b97f4a7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
    x ^ (x >> 31)
}

fn readers(scope: i64) -> u64 {
    match scope % 100 {
        0 => 256,
        1..=4 => 64,
        5..=19 => 16,
        20..=49 => 5,
        _ => 1,
    }
}

fn sketch(scope: i64, offset: u64, count: u64) -> ReachSketch {
    let mut result = ReachSketch::new(8, DOMAIN).unwrap();
    for reader in offset..offset + count {
        result.insert_hash(mixed(((scope as u64) << 32) | reader));
    }
    result
}

async fn owner(schema: &str) -> PgConnection {
    let url = current_analytics::url("MIGRATOR_URL", "tor_migrator");
    let mut conn = PgConnection::connect(&url).await.unwrap();
    let identity: (String, String) =
        sqlx::query_as("SELECT current_database()::text,current_user::text")
            .fetch_one(&mut conn)
            .await
            .unwrap();
    assert_eq!(identity.0, "tor_ci");
    assert_eq!(identity.1, "tor_migrator");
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
        "SET lock_timeout='30s'",
        "SET statement_timeout='60s'",
    ] {
        sqlx::query(sqlx::AssertSqlSafe(statement))
            .execute(&mut conn)
            .await
            .unwrap();
    }
    conn
}

fn linux_memory_kib() -> (u64, u64) {
    let status = std::fs::read_to_string("/proc/self/status").unwrap();
    let field = |name: &str| {
        status
            .lines()
            .find_map(|line| line.strip_prefix(name))
            .unwrap()
            .split_whitespace()
            .next()
            .unwrap()
            .parse::<u64>()
            .unwrap()
    };
    (field("VmRSS:"), field("VmHWM:"))
}

fn wire_alloc(rows: &[Vec<u8>], capacity: usize) -> usize {
    capacity * std::mem::size_of::<Vec<u8>>()
        + rows.iter().map(Vec::capacity).sum::<usize>()
}

// A receipt and both aggregate relations commit together. All writers take
// exact row locks first, in increasing scope order. Newly observed scopes
// are inserted in the same transaction, rather than pre-seeded.
async fn apply(
    conn: &mut PgConnection,
    receipt: i64,
    start: i64,
    end: i64,
    offset: u64,
    commit: bool,
) -> Option<usize> {
    assert!((1..=BATCH).contains(&(end - start)));
    let mut tx = conn.begin().await.unwrap();
    let admitted = sqlx::query("INSERT INTO scale_receipt VALUES($1) ON CONFLICT DO NOTHING")
        .bind(receipt)
        .execute(&mut *tx)
        .await
        .unwrap()
        .rows_affected();
    if admitted == 0 {
        tx.commit().await.unwrap();
        return None;
    }

    let keys: Vec<i64> = (start..end).collect();
    let counts: Vec<i64> = keys.iter().map(|&key| 2 * readers(key) as i64).collect();
    let deltas: Vec<Vec<u8>> = keys
        .iter()
        .map(|&key| sketch(key, offset, readers(key)).encode())
        .collect();
    let mut buffers = (keys.capacity() + counts.capacity()) * std::mem::size_of::<i64>()
        + wire_alloc(&deltas, deltas.capacity());

    let exact = sqlx::query(
        "INSERT INTO scale_exact(scope_id,views)
         SELECT * FROM unnest($1::bigint[],$2::bigint[]) ORDER BY 1
         ON CONFLICT(scope_id) DO UPDATE SET views=scale_exact.views+excluded.views",
    )
    .bind(&keys)
    .bind(&counts)
    .execute(&mut *tx)
    .await
    .unwrap()
    .rows_affected();
    assert_eq!(exact, keys.len() as u64);

    let inserted: Vec<i64> = sqlx::query_scalar(
        "INSERT INTO scale_sketch(scope_id,sketch)
         SELECT * FROM unnest($1::bigint[],$2::bytea[]) ORDER BY 1
         ON CONFLICT(scope_id) DO NOTHING RETURNING scope_id",
    )
    .bind(&keys)
    .bind(&deltas)
    .fetch_all(&mut *tx)
    .await
    .unwrap();
    let existing: Vec<(i64, Vec<u8>)> = if inserted.len() == keys.len() {
        Vec::new()
    } else {
        sqlx::query_as(
            "SELECT scope_id,sketch FROM scale_sketch
             WHERE scope_id=ANY($1::bigint[]) AND scope_id<>ALL($2::bigint[])
             ORDER BY scope_id FOR UPDATE",
        )
        .bind(&keys)
        .bind(&inserted)
        .fetch_all(&mut *tx)
        .await
        .unwrap()
    };
    assert_eq!(inserted.len() + existing.len(), keys.len());
    buffers += inserted.capacity() * std::mem::size_of::<i64>()
        + existing.capacity() * std::mem::size_of::<(i64, Vec<u8>)>()
        + existing.iter().map(|(_, bytes)| bytes.capacity()).sum::<usize>();

    let mut changed_keys = Vec::new();
    let mut changed_bytes = Vec::new();
    for (key, old) in existing {
        let index = keys.binary_search(&key).unwrap();
        let delta = ReachSketch::decode(&deltas[index]).unwrap();
        let mut current = ReachSketch::decode(&old).unwrap();
        if current.merge(&delta).unwrap() {
            changed_keys.push(key);
            changed_bytes.push(current.encode());
        }
    }
    buffers += changed_keys.capacity() * std::mem::size_of::<i64>()
        + wire_alloc(&changed_bytes, changed_bytes.capacity())
        + 4096; // Conservative allowance for two temporary p8 sketches.
    assert!(buffers <= BUFFER_BUDGET);
    if !changed_keys.is_empty() {
        let changed = sqlx::query(
            "UPDATE scale_sketch s SET sketch=v.sketch
             FROM unnest($1::bigint[],$2::bytea[]) AS v(scope_id,sketch)
             WHERE s.scope_id=v.scope_id",
        )
        .bind(&changed_keys)
        .bind(&changed_bytes)
        .execute(&mut *tx)
        .await
        .unwrap()
        .rows_affected();
        assert_eq!(changed, changed_keys.len() as u64);
    }
    if commit {
        tx.commit().await.unwrap();
    } else {
        tx.rollback().await.unwrap();
    }
    Some(buffers)
}

async fn run_worker(
    mut conn: PgConnection,
    start_gate: Arc<Barrier>,
    scopes: i64,
    worker: usize,
    workers: usize,
) -> usize {
    let end = 1 + BATCH;
    let receipt = -(worker as i64) - 1;
    let offset = worker as u64;
    start_gate.wait().await;
    // Every independent worker targets the same initially absent 512 scopes.
    // Worker zero rolls back once before retrying. No scope is preallocated.
    let mut peak = 0;
    if worker == 0 {
        peak = apply(&mut conn, receipt, 1, end, offset, false)
            .await
            .unwrap();
    }
    let committed = apply(&mut conn, receipt, 1, end, offset, true)
        .await
        .unwrap();
    peak = peak.max(committed);
    let replay = apply(&mut conn, receipt, 1, end, offset, true).await;
    assert_eq!(replay, None);
    for (index, start) in (end..=scopes).step_by(BATCH as usize).enumerate() {
        if index % workers == worker {
            let end = (start + BATCH).min(scopes + 1);
            let committed = apply(&mut conn, start, start, end, 0, true)
                .await
                .unwrap();
            peak = peak.max(committed);
        }
    }
    conn.close().await.unwrap();
    peak
}

// Stream all rows back in bounded chunks, not a sample and not an in-memory
// million-key map. The oracle reconstructs the independent expected input
// union; the core's separate register tests verify the sketch algorithm.
async fn verify(conn: &mut PgConnection, scopes: i64, workers: usize) {
    let totals: (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM scale_exact),
                (SELECT count(*) FROM scale_sketch),
                (SELECT count(*) FROM scale_receipt)",
    )
    .fetch_one(&mut *conn)
    .await
    .unwrap();
    let batches = (scopes + BATCH - 1) / BATCH;
    assert_eq!(totals, (scopes, scopes, batches - 1 + workers as i64));
    for start in (1..=scopes).step_by(BATCH as usize) {
        let end = (start + BATCH).min(scopes + 1);
        let rows: Vec<(i64, i64, Vec<u8>)> = sqlx::query_as(
            "SELECT e.scope_id,e.views,s.sketch
             FROM scale_exact e JOIN scale_sketch s USING(scope_id)
             WHERE e.scope_id >= $1 AND e.scope_id < $2 ORDER BY e.scope_id",
        )
        .bind(start)
        .bind(end)
        .fetch_all(&mut *conn)
        .await
        .unwrap();
        assert_eq!(rows.len(), (end - start) as usize);
        for ((key, views, bytes), expected) in rows.into_iter().zip(start..end) {
            assert_eq!(key, expected);
            let overlap = if key <= BATCH { workers as u64 } else { 1 };
            assert_eq!(views, (2 * readers(key) * overlap) as i64);
            let expected = sketch(key, 0, readers(key) + overlap - 1);
            assert_eq!(bytes, expected.encode());
        }
    }
}

async fn run_scale(conn: &mut PgConnection, schema: &str, scopes: i64, workers: usize) {
    sqlx::query("TRUNCATE scale_exact,scale_sketch,scale_receipt")
        .execute(&mut *conn)
        .await
        .unwrap();
    let wal: String = sqlx::query_scalar("SELECT pg_current_wal_insert_lsn()::text")
        .fetch_one(&mut *conn)
        .await
        .unwrap();
    let (rss_before, hwm_before) = linux_memory_kib();
    let began = Instant::now();
    let gate = Arc::new(Barrier::new(workers));
    let mut tasks = JoinSet::new();
    for worker in 0..workers {
        let connection = owner(schema).await;
        let gate = Arc::clone(&gate);
        tasks.spawn(run_worker(connection, gate, scopes, worker, workers));
    }
    let mut max_buffer = 0;
    while let Some(result) = tasks.join_next().await {
        max_buffer = max_buffer.max(result.unwrap());
    }
    let elapsed = began.elapsed().as_millis();
    let wal_bytes: i64 = sqlx::query_scalar(
        "SELECT pg_wal_lsn_diff(pg_current_wal_insert_lsn(),$1::text::pg_lsn)::bigint",
    )
    .bind(wal)
    .fetch_one(&mut *conn)
    .await
    .unwrap();
    let sizes: (i64, i64, i64) = sqlx::query_as(
        "SELECT pg_total_relation_size('scale_exact'),
                pg_total_relation_size('scale_sketch'),
                pg_total_relation_size('scale_receipt')",
    )
    .fetch_one(&mut *conn)
    .await
    .unwrap();
    let (rss_after, hwm_after) = linux_memory_kib();
    assert!(wal_bytes > 0 && hwm_after >= hwm_before && max_buffer > 0);
    verify(conn, scopes, workers).await;
    writeln!(
        std::io::stdout().lock(),
        "FLOW_HLL_SCALE_OK p=8 scopes={scopes} workers={workers} batch={BATCH} elapsed_ms={elapsed} exact_bytes={} sketch_bytes={} receipt_bytes={} cluster_wal_bytes={wal_bytes} tracked_worker_buffer_bytes={max_buffer} rss_before_kib={rss_before} rss_after_kib={rss_after} process_hwm_before_kib={hwm_before} process_hwm_after_kib={hwm_after} full_exact_parity=true full_byte_parity=true concurrent_creation=true rollback=true replay=true",
        sizes.0, sizes.1, sizes.2,
    )
    .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 8)]
#[ignore = "requires disposable PostgreSQL 18 tor_ci; dedicated scale evidence"]
async fn p8_scale_bounded_batches_and_concurrent_scope_creation() {
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .connect(&current_analytics::url("TEST_DATABASE_URL", "tor_app"))
        .await
        .unwrap();
    current_analytics::assert_schema(&pool).await;
    pool.close().await;
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let schema = format!("fn_hll_scale_{stamp}");
    let mut conn = owner("public").await;
    sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
        .execute(&mut conn)
        .await
        .unwrap();
    sqlx::query("SELECT set_config('search_path',$1,false)")
        .bind(&schema)
        .execute(&mut conn)
        .await
        .unwrap();
    let fsync: String = sqlx::query_scalar("SHOW fsync")
        .fetch_one(&mut conn)
        .await
        .unwrap();
    assert_eq!(fsync, "on");
    for statement in [
        "CREATE TABLE scale_exact(scope_id bigint PRIMARY KEY,views bigint NOT NULL CHECK(views>0))",
        "CREATE TABLE scale_sketch(scope_id bigint PRIMARY KEY,sketch bytea NOT NULL CHECK(octet_length(sketch) BETWEEN 15 AND 205))",
        "CREATE TABLE scale_receipt(batch_id bigint PRIMARY KEY)",
    ] {
        sqlx::query(sqlx::AssertSqlSafe(statement))
            .execute(&mut conn)
            .await
            .unwrap();
    }
    for (scopes, workers) in [(100_000, 1), (100_000, 2), (100_000, 4), (1_000_000, 8)] {
        run_scale(&mut conn, &schema, scopes, workers).await;
    }
    sqlx::query("DROP TABLE scale_exact,scale_sketch,scale_receipt")
        .execute(&mut conn)
        .await
        .unwrap();
    sqlx::query(sqlx::AssertSqlSafe(format!("DROP SCHEMA {schema}")))
        .execute(&mut conn)
        .await
        .unwrap();
    conn.close().await.unwrap();
}
