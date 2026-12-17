//! Synthetic HLL storage evidence, not a production table or identity writer.
use super::{flow_next_storage, Fixture};
use sqlx::{Connection, PgConnection};
use std::io::Write;
use std::time::Instant;
use tor_recommendations::domain::reach_sketch::ReachSketch;

#[path = "reach_storage/reach_updates.rs"]
mod reach_updates;

const ACTIVE_BOOKS: i64 = 4096;
const BATCH: i64 = 256;
const DOMAIN: u64 = 42;

#[derive(Default)]
struct Cost {
    wal: i64,
    commit_us: u128,
}

fn readers(book: i64) -> i64 {
    match book % 20 {
        0 => 1000,
        1..=3 => 100,
        4..=7 => 20,
        8..=12 => 5,
        _ => 1,
    }
}

// Deterministic synthetic identity hash; not a production hash authority.
fn mixed(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e3779b97f4a7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
    x ^ (x >> 31)
}

async fn insert(
    conn: &mut PgConnection,
    keys: &[i64],
    counts: &[i64],
    sketches: Option<&[Vec<u8>]>,
    cost: &mut Cost,
) {
    let before = flow_next_storage::wal_position(conn).await;
    let start = Instant::now();
    let mut tx = conn.begin().await.unwrap();
    let rows = match sketches {
        Some(bytes) => sqlx::query(
            "INSERT INTO reach_candidate(book_id,views,sketch)
                 SELECT * FROM unnest($1::bigint[],$2::bigint[],$3::bytea[])",
        )
        .bind(keys)
        .bind(counts)
        .bind(bytes)
        .execute(&mut *tx)
        .await
        .unwrap(),
        None => sqlx::query(
            "INSERT INTO reach_baseline(book_id,views)
                 SELECT * FROM unnest($1::bigint[],$2::bigint[])",
        )
        .bind(keys)
        .bind(counts)
        .execute(&mut *tx)
        .await
        .unwrap(),
    };
    assert_eq!(rows.rows_affected(), keys.len() as u64);
    tx.commit().await.unwrap();
    cost.commit_us += start.elapsed().as_micros();
    cost.wal += flow_next_storage::wal_since(conn, &before).await;
}

async fn compare_precision(conn: &mut PgConnection, p: u8) {
    sqlx::query("TRUNCATE reach_baseline,reach_candidate")
        .execute(&mut *conn)
        .await
        .unwrap();

    let mut baseline = Cost::default();
    let mut candidate = Cost::default();
    let mut wire_bytes = 0usize;
    let mut peak_batch_bytes = 0usize;
    let mut max_payload = 0usize;
    let mut generation_us = 0u128;
    let mut expected_views = 0i64;

    for start in (0..ACTIVE_BOOKS).step_by(BATCH as usize) {
        let began = Instant::now();
        let mut keys = Vec::with_capacity(BATCH as usize);
        let mut counts = Vec::with_capacity(BATCH as usize);
        let mut encoded = Vec::with_capacity(BATCH as usize);
        let mut batch_bytes = 0usize;

        for book in start..start + BATCH {
            let count = readers(book);
            // 4096 observed books spread across a million-key catalog;
            // unobserved scopes never allocate a row.
            keys.push(1 + book * 241);
            counts.push(count * 2);
            expected_views += count * 2;
            let mut sketch = ReachSketch::new(p, DOMAIN).unwrap();
            for reader in 0..count {
                let hash = mixed(reader as u64);
                sketch.insert_hash(hash);
                assert!(!sketch.insert_hash(hash));
            }
            max_payload = max_payload.max(sketch.allocated_payload_bytes());
            let bytes = sketch.encode();
            assert_eq!(bytes.len(), sketch.encoded_len());
            assert!(bytes.len() <= 13 + 3 * (1usize << p) / 4);
            batch_bytes += bytes.len();
            encoded.push(bytes);
        }
        generation_us += began.elapsed().as_micros();
        wire_bytes += batch_bytes;
        peak_batch_bytes = peak_batch_bytes.max(batch_bytes);

        // Counterbalance write order; both variants use identical batch sizes
        // and commit counts. The WAL measurement is cluster-wide, not a
        // precise statement-level attribution.
        if (start / BATCH + i64::from(p)) % 2 == 0 {
            insert(conn, &keys, &counts, None, &mut baseline).await;
            insert(conn, &keys, &counts, Some(&encoded), &mut candidate).await;
        } else {
            insert(conn, &keys, &counts, Some(&encoded), &mut candidate).await;
            insert(conn, &keys, &counts, None, &mut baseline).await;
        }

        let saved: Vec<(i64, i64, Vec<u8>)> = sqlx::query_as(
            "SELECT book_id,views,sketch FROM reach_candidate
             WHERE book_id BETWEEN $1 AND $2 ORDER BY book_id",
        )
        .bind(keys[0])
        .bind(keys[keys.len() - 1])
        .fetch_all(&mut *conn)
        .await
        .unwrap();
        assert_eq!(saved.len(), keys.len());
        for (i, (key, views, bytes)) in saved.into_iter().enumerate() {
            assert_eq!(key, keys[i]);
            assert_eq!(views, counts[i]);
            assert_eq!(bytes, encoded[i]);
            assert_eq!(ReachSketch::decode(&bytes).unwrap().encode(), bytes);
        }
    }

    // Independent Python register oracle for this fixed synthetic workload.
    // These are serialized bytes, not measured PostgreSQL heap or RSS.
    let (expected_wire, expected_peak) = match p {
        7 => (176_240, 11_120),
        8 => (238_970, 15_098),
        9 => (291_040, 18_400),
        10 => (374_680, 23_704),
        _ => unreachable!(),
    };
    assert_eq!(expected_views, 578_912);
    assert_eq!(wire_bytes, expected_wire);
    assert_eq!(peak_batch_bytes, expected_peak);

    let totals: (i64, i64, i64) = sqlx::query_as(
        "SELECT count(*),sum(c.views)::bigint,sum(octet_length(c.sketch))::bigint
         FROM reach_candidate c JOIN reach_baseline b USING(bucket_day,book_id)
         WHERE c.views=b.views",
    )
    .fetch_one(&mut *conn)
    .await
    .unwrap();
    assert_eq!(totals, (ACTIVE_BOOKS, expected_views, wire_bytes as i64));
    let sizes: (i64, i64, i64, i64, i64, i64) = sqlx::query_as(
        "SELECT pg_relation_size('reach_baseline'),
                pg_indexes_size('reach_baseline'),
                pg_total_relation_size('reach_baseline'),
                pg_relation_size('reach_candidate'),
                pg_indexes_size('reach_candidate'),
                pg_total_relation_size('reach_candidate')",
    )
    .fetch_one(&mut *conn)
    .await
    .unwrap();
    assert!(baseline.wal > 0 && candidate.wal > 0);
    writeln!(
        std::io::stdout().lock(),
        "FLOW_HLL_STORAGE p={p} catalog=1000000 active_books={ACTIVE_BOOKS} exact_views={expected_views} wire_bytes={wire_bytes} max_sketch_payload={max_payload} peak_batch_wire={peak_batch_bytes} sketch_struct_bytes={} generation_us={generation_us} baseline_heap={} baseline_indexes={} baseline_total={} candidate_heap={} candidate_indexes={} candidate_total={} baseline_commit_us={} candidate_commit_us={} baseline_wal_delta_bytes={} candidate_wal_delta_bytes={}",
        std::mem::size_of::<ReachSketch>(),
        sizes.0,
        sizes.1,
        sizes.2,
        sizes.3,
        sizes.4,
        sizes.5,
        baseline.commit_us,
        candidate.commit_us,
        baseline.wal,
        candidate.wal,
    )
    .unwrap();
}

pub(super) async fn compare_storage(f: &Fixture) {
    // Only the disposable migrator owns these logged experiment relations.
    let mut conn = f.flow_next_owner().await;
    let schema = format!("fn_hll_{}", f.actor);
    sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
        .execute(&mut conn)
        .await
        .unwrap();
    sqlx::query("SELECT set_config('search_path',$1,false)")
        .bind(&schema)
        .execute(&mut conn)
        .await
        .unwrap();
    let actual: String = sqlx::query_scalar("SELECT current_schema()::text")
        .fetch_one(&mut conn)
        .await
        .unwrap();
    assert_eq!(actual, schema);
    sqlx::query("SET synchronous_commit=on")
        .execute(&mut conn)
        .await
        .unwrap();
    let fsync: String = sqlx::query_scalar("SHOW fsync")
        .fetch_one(&mut conn)
        .await
        .unwrap();
    assert_eq!(fsync, "on");

    sqlx::query(
        "CREATE TABLE reach_baseline(
            bucket_day date NOT NULL DEFAULT DATE '2026-01-01',
            book_id bigint NOT NULL CHECK(book_id BETWEEN 1 AND 1000000),
            views bigint NOT NULL CHECK(views>0),
            PRIMARY KEY(bucket_day,book_id)
         )",
    )
    .execute(&mut conn)
    .await
    .unwrap();
    sqlx::query(
        "CREATE TABLE reach_candidate(
            bucket_day date NOT NULL DEFAULT DATE '2026-01-01',
            book_id bigint NOT NULL CHECK(book_id BETWEEN 1 AND 1000000),
            views bigint NOT NULL CHECK(views>0),
            sketch bytea NOT NULL CHECK(octet_length(sketch) BETWEEN 15 AND 781),
            PRIMARY KEY(bucket_day,book_id)
         )",
    )
    .execute(&mut conn)
    .await
    .unwrap();

    for p in [7, 8, 9, 10] {
        compare_precision(&mut conn, p).await;
    }

    reach_updates::compare_updates(f, &schema, &mut conn).await;

    for statement in ["DROP TABLE reach_candidate", "DROP TABLE reach_baseline"] {
        sqlx::query(sqlx::AssertSqlSafe(statement))
            .execute(&mut conn)
            .await
            .unwrap();
    }
    sqlx::query(sqlx::AssertSqlSafe(format!("DROP SCHEMA {schema}")))
        .execute(&mut conn)
        .await
        .unwrap();
    conn.close().await.unwrap();
    std::io::stdout()
        .lock()
        .write_all(b"FLOW_HLL_STORAGE_OK precisions=4 synthetic=true\n")
        .unwrap();
}
