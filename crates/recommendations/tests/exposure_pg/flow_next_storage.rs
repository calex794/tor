//! FLOW-NEXT evidence-only storage experiment in a private logged schema.
//! Synthetic bulk inserts measure proof layout, not the runtime collector.
use super::*;
use sqlx::{Connection, PgConnection};
use std::io::Write;

const CARDS_PER_PAGE: i64 = 65;

const LEGACY_INSERT: &str = r#"
INSERT INTO flow_next_legacy
 (digest,book_id,surface,campaign_id,campaign_revision,slot,
  issued_at,expires_at,bucket,rendered,viewed,clicked)
SELECT sha256(convert_to('card:'||p::text||':'||i::text,'UTF8')),
       1+(p*104729+i*7919)%1000000,'home',
       CASE WHEN $2 AND i%4=3 THEN 1+i ELSE 0 END,
       CASE WHEN $2 AND i%4=3 THEN 7 ELSE 0 END,
       CASE WHEN $2 AND i%4=3 THEN 'home_featured' ELSE '' END,
       stamp,stamp+interval '15 minutes',
       date_trunc('hour',stamp AT TIME ZONE 'UTC') AT TIME ZONE 'UTC',
       true,i<15,i=0
FROM generate_series(1,$1::bigint) p
CROSS JOIN generate_series(0,64::bigint) i
CROSS JOIN LATERAL (SELECT now()-(p%900)*interval '1 second' AS stamp) s
"#;

const PAGE_INSERT: &str = r#"
INSERT INTO flow_next_page
 (digest,card_count,manifest,issued_at,expires_at,bucket,rendered,viewed,clicked)
SELECT sha256(convert_to('page:'||p::text,'UTF8')),65,
       decode('0141','hex')||
       string_agg(int8send(1+(p*104729+i*7919)%1000000)||
          CASE WHEN $2 AND i%4=3
            THEN decode('06','hex')||int8send(1+i)||int8send(7::bigint)
            ELSE decode('00','hex') END, ''::bytea ORDER BY i),
       stamp,stamp+interval '15 minutes',
       date_trunc('hour',stamp AT TIME ZONE 'UTC') AT TIME ZONE 'UTC',
       decode('ffffffffffffffff01','hex'),
       decode('ff7f00000000000000','hex'),
       decode('010000000000000000','hex')
FROM generate_series(1,$1::bigint) p
CROSS JOIN generate_series(0,64::bigint) i
CROSS JOIN LATERAL (SELECT now()-(p%900)*interval '1 second' AS stamp) s
GROUP BY p,stamp
"#;

pub(super) async fn wal_position(conn: &mut PgConnection) -> String {
    sqlx::query_scalar("SELECT pg_current_wal_insert_lsn()::text")
        .fetch_one(conn)
        .await
        .unwrap()
}

pub(super) async fn wal_since(conn: &mut PgConnection, before: &str) -> i64 {
    sqlx::query_scalar(
        "SELECT pg_wal_lsn_diff(pg_current_wal_insert_lsn(),$1::text::pg_lsn)::bigint",
    )
    .bind(before)
    .fetch_one(conn)
    .await
    .unwrap()
}

async fn insert(
    conn: &mut PgConnection,
    statement: &'static str,
    pages: i64,
    mixed: bool,
) -> (u64, u128, i64) {
    let before = wal_position(conn).await;
    let start = std::time::Instant::now();
    let mut tx = conn.begin().await.unwrap();
    let rows = sqlx::query(sqlx::AssertSqlSafe(statement))
        .bind(pages)
        .bind(mixed)
        .execute(&mut *tx)
        .await
        .unwrap()
        .rows_affected();
    tx.commit().await.unwrap();
    let elapsed = start.elapsed().as_micros();
    let wal = wal_since(conn, &before).await;
    assert!(wal > 0);
    (rows, elapsed, wal)
}

pub(super) async fn compare_storage(f: &Fixture) {
    // Ordinary logged tables, owned by the disposable schema owner.
    // No installed schema, app privileges, or actual proof rows modified.
    let mut conn = f.flow_next_owner().await;
    let schema = format!("fn_storage_{}", f.actor);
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
        "CREATE TABLE flow_next_legacy
         (LIKE public.flow_observation_proofs INCLUDING ALL)",
    )
    .execute(&mut conn)
    .await
    .unwrap();
    sqlx::query(
        "CREATE TABLE flow_next_page (
           digest bytea PRIMARY KEY CHECK(octet_length(digest)=32),
           card_count smallint NOT NULL CHECK(card_count BETWEEN 1 AND 128),
           manifest bytea NOT NULL,
           issued_at timestamptz NOT NULL,
           expires_at timestamptz NOT NULL,
           bucket timestamptz NOT NULL,
           rendered bytea NOT NULL CHECK(octet_length(rendered)=(card_count+7)/8),
           viewed bytea NOT NULL CHECK(octet_length(viewed)=(card_count+7)/8),
           clicked bytea NOT NULL CHECK(octet_length(clicked)=(card_count+7)/8),
           CHECK(expires_at=issued_at+interval '15 minutes')
         )",
    )
    .execute(&mut conn)
    .await
    .unwrap();
    sqlx::query("CREATE INDEX ON flow_next_page(expires_at,digest)")
        .execute(&mut conn)
        .await
        .unwrap();

    let logged: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace
         WHERE n.nspname=$1 AND c.relname IN ('flow_next_legacy','flow_next_page')
           AND c.relpersistence='p' AND c.relkind='r'",
    )
    .bind(&schema)
    .fetch_one(&mut conn)
    .await
    .unwrap();
    assert_eq!(logged, 2);

    // Counterbalance write order and measure real commits. WAL LSN deltas
    // are cluster-wide, including any concurrent background WAL; not exact
    // per-statement attribution. DDL/truncation excluded from timed writes.
    for (pages, mixed, page_first) in [
        (1000_i64, false, false),
        (1000, true, true),
        (10000, true, false),
    ] {
        sqlx::query("TRUNCATE flow_next_legacy,flow_next_page")
            .execute(&mut conn)
            .await
            .unwrap();
        let (legacy, page) = if page_first {
            let page = insert(&mut conn, PAGE_INSERT, pages, mixed).await;
            let legacy = insert(&mut conn, LEGACY_INSERT, pages, mixed).await;
            (legacy, page)
        } else {
            let legacy = insert(&mut conn, LEGACY_INSERT, pages, mixed).await;
            let page = insert(&mut conn, PAGE_INSERT, pages, mixed).await;
            (legacy, page)
        };
        let (legacy_rows, legacy_us, legacy_wal) = legacy;
        let (page_rows, page_us, page_wal) = page;
        assert_eq!(legacy_rows, u64::try_from(pages * CARDS_PER_PAGE).unwrap());
        assert_eq!(page_rows, u64::try_from(pages).unwrap());

        let legacy: (i64, i64, i64, i64, i64) = sqlx::query_as(
            "SELECT count(*),count(*) FILTER(WHERE rendered),
              count(*) FILTER(WHERE viewed),count(*) FILTER(WHERE clicked),
              count(*) FILTER(WHERE NOT viewed) FROM flow_next_legacy",
        )
        .fetch_one(&mut conn)
        .await
        .unwrap();
        let page: (i64, i64, i64, i64, i64) = sqlx::query_as(
            "SELECT sum(card_count)::bigint,sum(bit_count(rendered))::bigint,
              sum(bit_count(viewed))::bigint,sum(bit_count(clicked))::bigint,
              sum(card_count-bit_count(viewed))::bigint FROM flow_next_page",
        )
        .fetch_one(&mut conn)
        .await
        .unwrap();
        assert_eq!(legacy, page);
        assert_eq!(
            page,
            (pages * 65, pages * 65, pages * 15, pages, pages * 50)
        );
        let expected_len = if mixed { 843_i32 } else { 587_i32 };
        let manifest_ok: bool = sqlx::query_scalar(
            "SELECT bool_and(get_byte(manifest,0)=1 AND get_byte(manifest,1)=65
                 AND octet_length(manifest)=$1) FROM flow_next_page",
        )
        .bind(expected_len)
        .fetch_one(&mut conn)
        .await
        .unwrap();
        assert!(manifest_ok);
        let sizes: (i64, i64, i64, i64, i64, i64) = sqlx::query_as(
            "SELECT pg_relation_size('flow_next_legacy'),
                    pg_indexes_size('flow_next_legacy'),
                    pg_total_relation_size('flow_next_legacy'),
                    pg_relation_size('flow_next_page'),
                    pg_indexes_size('flow_next_page'),
                    pg_total_relation_size('flow_next_page')",
        )
        .fetch_one(&mut conn)
        .await
        .unwrap();
        // Direct stdout preserves numeric evidence in the default Rust
        // test harness, which otherwise captures successful println! output.
        writeln!(
            std::io::stdout().lock(),
            "FLOW_NEXT_STORAGE pages={pages} mixed={mixed} page_first={page_first} cards={} manifest_bytes={expected_len} legacy_heap={} legacy_indexes={} legacy_total={} page_heap={} page_indexes={} page_total={} legacy_commit_us={legacy_us} page_commit_us={page_us} legacy_wal_delta_bytes={legacy_wal} page_wal_delta_bytes={page_wal}",
            pages * CARDS_PER_PAGE,
            sizes.0, sizes.1, sizes.2, sizes.3, sizes.4, sizes.5,
        )
        .unwrap();
    }
    for statement in ["DROP TABLE flow_next_page", "DROP TABLE flow_next_legacy"] {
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
        .write_all(b"FLOW_NEXT_STORAGE_OK cohorts=3 logged=true\n")
        .unwrap();
}
