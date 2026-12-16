//! Synthetic transactional update experiment: split exact counters from HLL.
use super::flow_next_storage::{wal_position, wal_since};
use sqlx::{Connection, PgConnection};
use std::io::Write;
use std::time::Instant;
use tor_recommendations::domain::reach_sketch::ReachSketch;

const BOOKS: i64 = 256;
const DOMAIN: u64 = 42;

fn mixed(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e3779b97f4a7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
    x ^ (x >> 31)
}

fn add_readers(sketch: &mut ReachSketch, book: i64, start: u64, count: u64) {
    for reader in start..start + count {
        sketch.insert_hash(mixed(((book as u64) << 32) | reader));
    }
}

fn first_reader(book: i64, batch: i64) -> u64 {
    match batch {
        1 => 0,
        2 if book % 4 == 0 => 64,
        2 => 0,
        3 => 80,
        _ => unreachable!(),
    }
}

async fn seed(conn: &mut PgConnection) {
    sqlx::query("TRUNCATE reach_update_receipt,reach_update_exact,reach_update_sketch")
        .execute(&mut *conn)
        .await
        .unwrap();
    let mut keys = Vec::new();
    let mut bytes = Vec::new();
    for book in 1..=BOOKS {
        let mut sketch = ReachSketch::new(8, DOMAIN).unwrap();
        add_readers(&mut sketch, book, 0, 64);
        keys.push(book);
        bytes.push(sketch.encode());
    }
    let mut tx = conn.begin().await.unwrap();
    sqlx::query(
        "INSERT INTO reach_update_exact(book_id,views)
         SELECT book_id,64 FROM unnest($1::bigint[]) AS t(book_id)",
    )
    .bind(&keys)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO reach_update_sketch(book_id,sketch)
         SELECT * FROM unnest($1::bigint[],$2::bytea[])",
    )
    .bind(&keys)
    .bind(&bytes)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
}

// Fixture batch IDs have a fixed deterministic meaning, not a production
// identity, receipt protocol or authorization mechanism. The receipt, exact
// counters and sketch writes share a transaction. The experiment pre-seeds
// all active keys; concurrent creation of new scopes is not covered.
async fn apply_batch(
    conn: &mut PgConnection,
    batch: i64,
    force: bool,
    commit: bool,
) -> (u64, u64) {
    let before = wal_position(conn).await;
    let began = Instant::now();
    let mut tx = conn.begin().await.unwrap();
    let receipt = sqlx::query(
        "INSERT INTO reach_update_receipt(batch_id) VALUES($1)
         ON CONFLICT DO NOTHING",
    )
    .bind(batch)
    .execute(&mut *tx)
    .await
    .unwrap()
    .rows_affected();

    if receipt == 0 {
        tx.commit().await.unwrap();
        return (0, 0);
    }

    let rows: Vec<(i64, Vec<u8>)> = sqlx::query_as(
        "SELECT book_id,sketch FROM reach_update_sketch ORDER BY book_id FOR UPDATE",
    )
    .fetch_all(&mut *tx)
    .await
    .unwrap();
    assert_eq!(rows.len(), BOOKS as usize);
    let mut keys = Vec::new();
    let mut bytes = Vec::new();
    let mut changed = 0u64;
    for (book, old_bytes) in rows {
        let mut sketch = ReachSketch::decode(&old_bytes).unwrap();
        let mut delta = ReachSketch::new(8, DOMAIN).unwrap();
        add_readers(&mut delta, book, first_reader(book, batch), 16);
        let merged = sketch.merge(&delta).unwrap();
        let next = sketch.encode();
        let different = next != old_bytes;
        assert_eq!(merged, different);
        changed += u64::from(different);
        if force || different {
            keys.push(book);
            bytes.push(next);
        }
    }

    let written = if keys.is_empty() {
        0
    } else {
        sqlx::query(
            "UPDATE reach_update_sketch s SET sketch=v.sketch
             FROM unnest($1::bigint[],$2::bytea[]) AS v(book_id,sketch)
             WHERE s.book_id=v.book_id",
        )
        .bind(&keys)
        .bind(&bytes)
        .execute(&mut *tx)
        .await
        .unwrap()
        .rows_affected()
    };
    assert_eq!(written, keys.len() as u64);

    let exact = sqlx::query("UPDATE reach_update_exact SET views=views+16")
        .execute(&mut *tx)
        .await
        .unwrap()
        .rows_affected();
    assert_eq!(exact, BOOKS as u64);
    if commit {
        tx.commit().await.unwrap();
    } else {
        tx.rollback().await.unwrap();
    }
    let elapsed = began.elapsed().as_micros();
    let wal = wal_since(conn, &before).await;
    writeln!(
        std::io::stdout().lock(),
        "FLOW_HLL_UPDATE batch={batch} force={force} committed={commit} changed={changed} sketch_rows_written={written} exact_rows_written={exact} transaction_us={elapsed} cluster_wal_delta_bytes={wal}",
    )
    .unwrap();
    (changed, written)
}

async fn snapshot(conn: &mut PgConnection) -> Vec<(i64, i64, Vec<u8>)> {
    sqlx::query_as(
        "SELECT e.book_id,e.views,s.sketch FROM reach_update_exact e
         JOIN reach_update_sketch s USING(book_id) ORDER BY e.book_id",
    )
    .fetch_all(&mut *conn)
    .await
    .unwrap()
}

async fn receipt_count(conn: &mut PgConnection) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM reach_update_receipt")
        .fetch_one(&mut *conn)
        .await
        .unwrap()
}

async fn compare_mode(conn: &mut PgConnection, force: bool) -> Vec<(i64, i64, Vec<u8>)> {
    seed(conn).await;
    let (_, first) = apply_batch(conn, 1, force, true).await;
    assert_eq!(first, if force { 256 } else { 0 });
    let after_first = snapshot(conn).await;
    assert_eq!(apply_batch(conn, 1, force, true).await, (0, 0));
    assert_eq!(snapshot(conn).await, after_first);
    assert_eq!(receipt_count(conn).await, 1);

    assert_eq!(
        apply_batch(conn, 2, force, true).await,
        (64, if force { 256 } else { 64 })
    );
    let before_rollback = snapshot(conn).await;
    assert_eq!(apply_batch(conn, 3, force, false).await, (256, 256));
    assert_eq!(snapshot(conn).await, before_rollback);
    assert_eq!(receipt_count(conn).await, 2);
    assert_eq!(apply_batch(conn, 3, force, true).await, (256, 256));
    let final_rows = snapshot(conn).await;
    assert_eq!(apply_batch(conn, 3, force, true).await, (0, 0));
    assert_eq!(snapshot(conn).await, final_rows);
    assert_eq!(receipt_count(conn).await, 3);
    assert_eq!(final_rows.len(), BOOKS as usize);

    // Independent event selection, single full sketch per book as the union
    // oracle. Exact counts include repeat views; retries do not count twice.
    for (book, views, bytes) in &final_rows {
        assert_eq!(*views, 112);
        let mut expected = ReachSketch::new(8, DOMAIN).unwrap();
        add_readers(&mut expected, *book, 0, 64);
        if book % 4 == 0 {
            add_readers(&mut expected, *book, 64, 16);
        }
        add_readers(&mut expected, *book, 80, 16);
        assert_eq!(*bytes, expected.encode());
    }
    final_rows
}

pub(super) async fn compare_updates(conn: &mut PgConnection) {
    sqlx::query(
        "CREATE TABLE reach_update_exact(
            book_id bigint PRIMARY KEY,views bigint NOT NULL CHECK(views>=0)
         )",
    )
    .execute(&mut *conn)
    .await
    .unwrap();
    sqlx::query(
        "CREATE TABLE reach_update_sketch(
            book_id bigint PRIMARY KEY,
            sketch bytea NOT NULL CHECK(octet_length(sketch) BETWEEN 15 AND 205)
         )",
    )
    .execute(&mut *conn)
    .await
    .unwrap();
    sqlx::query("CREATE TABLE reach_update_receipt(batch_id bigint PRIMARY KEY)")
        .execute(&mut *conn)
        .await
        .unwrap();

    let forced = compare_mode(conn, true).await;
    let optimized = compare_mode(conn, false).await;
    assert_eq!(forced, optimized);
    for statement in [
        "DROP TABLE reach_update_receipt",
        "DROP TABLE reach_update_sketch",
        "DROP TABLE reach_update_exact",
    ] {
        sqlx::query(sqlx::AssertSqlSafe(statement))
            .execute(&mut *conn)
            .await
            .unwrap();
    }
    std::io::stdout()
        .lock()
        .write_all(b"FLOW_HLL_UPDATE_OK modes=2 exact_parity=true rollback=true replay=true\n")
        .unwrap();
}
