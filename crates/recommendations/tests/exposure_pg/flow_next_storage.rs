//! FLOW-NEXT evidence-only storage experiment. All relations are temporary,
//! all card data synthetic; this does not benchmark the runtime collector.
use super::*;
use sqlx::Connection;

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

pub(super) async fn compare_storage(f: &Fixture) {
    // Existing disposable PostgreSQL guard is supplied by Fixture::new.
    // No persistent schema/cap modification, no access to actual proof rows.
    let mut conn = f.flow_next_owner().await;
    let mut tx = conn.begin().await.unwrap();
    let role: String = sqlx::query_scalar("SELECT current_database()||'|'||current_user")
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    assert_eq!(role, "tor_ci|tor_migrator");
    sqlx::query(
        "CREATE TEMP TABLE flow_next_legacy
         (LIKE public.flow_observation_proofs INCLUDING ALL) ON COMMIT DROP",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "CREATE TEMP TABLE flow_next_page (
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
         ) ON COMMIT DROP",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query("CREATE INDEX ON flow_next_page(expires_at,digest)")
        .execute(&mut *tx)
        .await
        .unwrap();

    // Two sizes and two placement mixes. These are storage cohorts, not
    // a live million-book catalogue, WAL, or concurrent insertion test.
    for (pages, mixed) in [(1000_i64, false), (1000, true), (10000, true)] {
        sqlx::query("TRUNCATE flow_next_legacy,flow_next_page")
            .execute(&mut *tx)
            .await
            .unwrap();
        let start = std::time::Instant::now();
        let inserted = sqlx::query(LEGACY_INSERT)
            .bind(pages)
            .bind(mixed)
            .execute(&mut *tx)
            .await
            .unwrap()
            .rows_affected();
        let legacy_us = start.elapsed().as_micros();
        assert_eq!(inserted, u64::try_from(pages * CARDS_PER_PAGE).unwrap());
        let start = std::time::Instant::now();
        let inserted = sqlx::query(PAGE_INSERT)
            .bind(pages)
            .bind(mixed)
            .execute(&mut *tx)
            .await
            .unwrap()
            .rows_affected();
        let page_us = start.elapsed().as_micros();
        assert_eq!(inserted, u64::try_from(pages).unwrap());

        let legacy: (i64, i64, i64, i64, i64) = sqlx::query_as(
            "SELECT count(*),count(*) FILTER(WHERE rendered),
              count(*) FILTER(WHERE viewed),count(*) FILTER(WHERE clicked),
              count(*) FILTER(WHERE NOT viewed) FROM flow_next_legacy",
        )
        .fetch_one(&mut *tx)
        .await
        .unwrap();
        let page: (i64, i64, i64, i64, i64) = sqlx::query_as(
            "SELECT sum(card_count)::bigint,sum(bit_count(rendered))::bigint,
              sum(bit_count(viewed))::bigint,sum(bit_count(clicked))::bigint,
              sum(card_count-bit_count(viewed))::bigint FROM flow_next_page",
        )
        .fetch_one(&mut *tx)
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
        .fetch_one(&mut *tx)
        .await
        .unwrap();
        assert!(manifest_ok);
        let sizes: (i64, i64, i64, i64, i64, i64) = sqlx::query_as(
            "SELECT pg_relation_size('pg_temp.flow_next_legacy'),
                    pg_indexes_size('pg_temp.flow_next_legacy'),
                    pg_total_relation_size('pg_temp.flow_next_legacy'),
                    pg_relation_size('pg_temp.flow_next_page'),
                    pg_indexes_size('pg_temp.flow_next_page'),
                    pg_total_relation_size('pg_temp.flow_next_page')",
        )
        .fetch_one(&mut *tx)
        .await
        .unwrap();
        println!(
            "FLOW_NEXT_STORAGE pages={pages} mixed={mixed} cards={} manifest_bytes={expected_len} legacy_heap={} legacy_indexes={} legacy_total={} page_heap={} page_indexes={} page_total={} legacy_insert_us={legacy_us} page_insert_us={page_us}",
            pages * CARDS_PER_PAGE,
            sizes.0, sizes.1, sizes.2, sizes.3, sizes.4, sizes.5,
        );
    }
    tx.rollback().await.unwrap();
    println!("FLOW_NEXT_STORAGE_OK cohorts=3");
}
