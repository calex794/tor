//! Transactional journal experiments, confined to disposable PostgreSQL.
//! Temporary relations test atomicity; recovery tests use logged relations.
use super::*;
use sqlx::{Connection, PgConnection, Postgres, Transaction};

#[path = "flow_next_journal/integrated.rs"]
mod integrated;
#[path = "flow_next_journal/projection.rs"]
mod projection;
#[path = "flow_next_journal/recovery.rs"]
mod recovery;
#[path = "flow_next_journal/retention.rs"]
mod retention;

type Masks = [u128; 3];

fn evidence(message: &str) {
    use std::io::Write;
    writeln!(std::io::stdout().lock(), "{message}").unwrap();
}

#[derive(Debug, PartialEq, Eq)]
enum Ack {
    Stored(Masks),
    Existing(Masks),
    Conflict,
    Capacity,
    Missing,
    Expired,
    Invalid,
}

fn wire(mask: u128) -> String {
    format!("{mask:0128b}")
}

fn parse(mask: &str) -> u128 {
    u128::from_str_radix(mask, 2).unwrap()
}

fn payload(masks: Masks) -> Vec<u8> {
    masks.into_iter().flat_map(u128::to_le_bytes).collect()
}

async fn install(conn: &mut PgConnection, temporary: bool) {
    for statement in [
        "CREATE TEMP TABLE fn_page (
           id bigint PRIMARY KEY, cards smallint NOT NULL CHECK(cards BETWEEN 1 AND 128),
           issued_at timestamptz NOT NULL, expires_at timestamptz NOT NULL,
           closed boolean NOT NULL DEFAULT false,
           rendered bit(128) NOT NULL DEFAULT B'0'::bit(128),
           viewed bit(128) NOT NULL DEFAULT B'0'::bit(128),
           clicked bit(128) NOT NULL DEFAULT B'0'::bit(128),
           CHECK(expires_at=issued_at+interval '15 minutes')
         )",
        "CREATE TEMP TABLE fn_batch (
           page bigint NOT NULL REFERENCES fn_page(id), batch bigint NOT NULL CHECK(batch>0),
           request bytea NOT NULL CHECK(octet_length(request) IN (32,48)),
           accepted_at timestamptz NOT NULL,
           rendered bit(128) NOT NULL, viewed bit(128) NOT NULL, clicked bit(128) NOT NULL,
           applied boolean NOT NULL DEFAULT false, PRIMARY KEY(page,batch)
         )",
        "CREATE TEMP TABLE fn_count (
           page bigint NOT NULL REFERENCES fn_page(id), slot integer NOT NULL,
           opportunities integer NOT NULL DEFAULT 1 CHECK(opportunities=1),
           rendered integer NOT NULL DEFAULT 0 CHECK(rendered BETWEEN 0 AND 1),
           viewed integer NOT NULL DEFAULT 0 CHECK(viewed BETWEEN 0 AND rendered),
           clicked integer NOT NULL DEFAULT 0 CHECK(clicked BETWEEN 0 AND rendered),
           unseen integer NOT NULL DEFAULT 0 CHECK(unseen BETWEEN 0 AND 1),
           PRIMARY KEY(page,slot)
         )",
    ] {
        let ddl = if temporary {
            statement.to_owned()
        } else {
            statement.replace("CREATE TEMP TABLE", "CREATE TABLE")
        };
        sqlx::query(sqlx::AssertSqlSafe(ddl))
            .execute(&mut *conn)
            .await
            .unwrap();
    }
}

async fn issue_page(conn: &mut PgConnection, page: i64, old: bool) {
    let mut tx = conn.begin().await.unwrap();
    sqlx::query(
        "WITH t AS (SELECT clock_timestamp()-CASE WHEN $2
           THEN interval '16 minutes' ELSE interval '2 seconds' END AS issued)
         INSERT INTO fn_page(id,cards,issued_at,expires_at)
         SELECT $1,65,issued,issued+interval '15 minutes' FROM t",
    )
    .bind(page)
    .bind(old)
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

// The allowed mask represents a trusted synthetic authority result. The
// runtime must validate live ACL and view evidence in the acceptance
// transaction; this experiment deliberately does not implement that gate.
async fn append(
    conn: &mut PgConnection,
    page: i64,
    batch: i64,
    requested: Masks,
    allowed: u128,
) -> Ack {
    let mut tx = conn.begin().await.unwrap();
    let row: Option<i16> = sqlx::query_scalar("SELECT cards FROM fn_page WHERE id=$1 FOR UPDATE")
        .bind(page)
        .fetch_optional(&mut *tx)
        .await
        .unwrap();
    let Some(cards) = row else {
        tx.rollback().await.unwrap();
        return Ack::Missing;
    };
    let limit = u128::MAX >> (128 - u32::try_from(cards).unwrap());
    if batch <= 0 || (requested[0] | requested[1] | requested[2] | allowed) & !limit != 0 {
        tx.rollback().await.unwrap();
        return Ack::Invalid;
    }
    let bytes = payload(requested);
    let old: Option<(Vec<u8>, String, String, String)> = sqlx::query_as(
        "SELECT request,rendered::text,viewed::text,clicked::text
         FROM fn_batch WHERE page=$1 AND batch=$2",
    )
    .bind(page)
    .bind(batch)
    .fetch_optional(&mut *tx)
    .await
    .unwrap();
    if let Some((old, rendered, viewed, clicked)) = old {
        tx.commit().await.unwrap();
        return if old == bytes {
            Ack::Existing([parse(&rendered), parse(&viewed), parse(&clicked)])
        } else {
            Ack::Conflict
        };
    }
    let accepted = requested.map(|mask| mask & allowed);
    let inserted = sqlx::query(
        "WITH stamp AS MATERIALIZED (SELECT clock_timestamp() AS ts)
         INSERT INTO fn_batch(page,batch,request,rendered,viewed,clicked,accepted_at)
         SELECT p.id,$2,$3,$4::text::bit(128),$5::text::bit(128),$6::text::bit(128),s.ts
         FROM fn_page p CROSS JOIN stamp s WHERE p.id=$1 AND NOT p.closed
           AND s.ts>=p.issued_at AND s.ts<p.expires_at",
    )
    .bind(page)
    .bind(batch)
    .bind(bytes)
    .bind(wire(accepted[0]))
    .bind(wire(accepted[1]))
    .bind(wire(accepted[2]))
    .execute(&mut *tx)
    .await
    .unwrap();
    if inserted.rows_affected() != 1 {
        tx.rollback().await.unwrap();
        return Ack::Expired;
    }
    // An ACK is constructed only after successful COMMIT.
    tx.commit().await.unwrap();
    Ack::Stored(accepted)
}

// Lock order is page then batch, shared with acceptance and expiry.
// The state, per-slot increments and applied receipt are one transaction.
async fn project(tx: &mut Transaction<'_, Postgres>, page: i64) -> bool {
    project_many(tx, page, 1).await == 1
}

async fn project_many(tx: &mut Transaction<'_, Postgres>, page: i64, limit: i64) -> usize {
    assert!((1..=8).contains(&limit));
    let old: (String, String, String) = sqlx::query_as(
        "SELECT rendered::text,viewed::text,clicked::text
         FROM fn_page WHERE id=$1 AND NOT closed FOR UPDATE",
    )
    .bind(page)
    .fetch_one(&mut **tx)
    .await
    .unwrap();
    let batches: Vec<(i64, String, String, String)> = sqlx::query_as(
        "SELECT batch,rendered::text,viewed::text,clicked::text
         FROM fn_batch WHERE page=$1 AND NOT applied ORDER BY batch LIMIT $2 FOR UPDATE",
    )
    .bind(page)
    .bind(limit)
    .fetch_all(&mut **tx)
    .await
    .unwrap();
    if batches.is_empty() {
        return 0;
    }
    let old = [parse(&old.0), parse(&old.1), parse(&old.2)];
    let mut incoming = [0; 3];
    let mut ids = Vec::with_capacity(batches.len());
    for (batch, rendered, viewed, clicked) in batches {
        ids.push(batch);
        incoming[0] |= parse(&rendered);
        incoming[1] |= parse(&viewed);
        incoming[2] |= parse(&clicked);
    }
    let next = [
        old[0] | incoming[0] | incoming[1] | incoming[2],
        old[1] | incoming[1],
        old[2] | incoming[2],
    ];
    let delta: Masks = std::array::from_fn(|i| next[i] & !old[i]);
    sqlx::query(
        "UPDATE fn_page SET rendered=$2::text::bit(128),viewed=$3::text::bit(128),
         clicked=$4::text::bit(128) WHERE id=$1",
    )
    .bind(page)
    .bind(wire(next[0]))
    .bind(wire(next[1]))
    .bind(wire(next[2]))
    .execute(&mut **tx)
    .await
    .unwrap();
    sqlx::query(
        "UPDATE fn_count SET rendered=rendered+get_bit($2::text::bit(128),127-slot),
          viewed=viewed+get_bit($3::text::bit(128),127-slot),
          clicked=clicked+get_bit($4::text::bit(128),127-slot) WHERE page=$1",
    )
    .bind(page)
    .bind(wire(delta[0]))
    .bind(wire(delta[1]))
    .bind(wire(delta[2]))
    .execute(&mut **tx)
    .await
    .unwrap();
    let updated =
        sqlx::query("UPDATE fn_batch SET applied=true WHERE page=$1 AND batch=ANY($2::bigint[])")
            .bind(page)
            .bind(&ids)
            .execute(&mut **tx)
            .await
            .unwrap();
    assert_eq!(updated.rows_affected(), u64::try_from(ids.len()).unwrap());
    ids.len()
}

async fn counts(conn: &mut PgConnection, page: i64) -> (i64, i64, i64, i64, i64) {
    sqlx::query_as(
        "SELECT sum(opportunities),sum(rendered),sum(viewed),sum(clicked),sum(unseen)
         FROM fn_count WHERE page=$1",
    )
    .bind(page)
    .fetch_one(&mut *conn)
    .await
    .unwrap()
}

// Finalization cannot pass a previously committed, unprojected batch.
// No new acceptance is possible after the database-clock expiry.
async fn close_expired(conn: &mut PgConnection, page: i64) -> bool {
    let mut tx = conn.begin().await.unwrap();
    let ready: bool = sqlx::query_scalar(
        "SELECT NOT closed AND expires_at<=clock_timestamp()
         FROM fn_page WHERE id=$1 FOR UPDATE",
    )
    .bind(page)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    let pending: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM fn_batch WHERE page=$1 AND NOT applied)")
            .bind(page)
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    if !ready || pending {
        tx.rollback().await.unwrap();
        return false;
    }
    sqlx::query("UPDATE fn_count SET unseen=1-viewed WHERE page=$1")
        .bind(page)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("UPDATE fn_page SET closed=true WHERE id=$1")
        .bind(page)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    true
}

pub(super) async fn compare_journal(f: &Fixture) {
    let mut conn = f.flow_next_owner().await;
    install(&mut conn, true).await;
    issue_page(&mut conn, 1, false).await;
    let high = 1_u128 << 64;
    let mask = high | 15;
    assert_eq!(append(&mut conn, 9, 1, [1, 0, 0], mask).await, Ack::Missing);
    assert_eq!(append(&mut conn, 1, 0, [1, 0, 0], mask).await, Ack::Invalid);
    assert_eq!(
        append(&mut conn, 1, 1, [1_u128 << 65, 0, 0], mask).await,
        Ack::Invalid
    );
    let a = [1, high | 2, 4];
    // Lose the successful ACK, then retry after authority changed.
    assert_eq!(append(&mut conn, 1, 2, a, mask).await, Ack::Stored(a));
    assert_eq!(append(&mut conn, 1, 2, a, 0).await, Ack::Existing(a));
    assert_eq!(append(&mut conn, 1, 2, [0; 3], mask).await, Ack::Conflict);
    // A lower batch ID arrives later. A different ID carrying a repeated
    // event is retained, but its projection must have zero duplicate delta.
    let b = [8, 2, high];
    assert_eq!(append(&mut conn, 1, 1, b, mask).await, Ack::Stored(b));
    assert_eq!(append(&mut conn, 1, 3, a, mask).await, Ack::Stored(a));
    let denied = [16, 16, 16];
    assert_eq!(
        append(&mut conn, 1, 4, denied, mask).await,
        Ack::Stored([0; 3])
    );
    assert_eq!(counts(&mut conn, 1).await, (65, 0, 0, 0, 0));
    // Simulate process interruption before projection COMMIT.
    let mut tx = conn.begin().await.unwrap();
    assert!(project(&mut tx, 1).await);
    tx.rollback().await.unwrap();
    assert_eq!(counts(&mut conn, 1).await, (65, 0, 0, 0, 0));
    for _ in 0..4 {
        let mut tx = conn.begin().await.unwrap();
        assert!(project(&mut tx, 1).await);
        tx.commit().await.unwrap();
    }
    let mut tx = conn.begin().await.unwrap();
    assert!(!project(&mut tx, 1).await);
    tx.commit().await.unwrap();
    assert_eq!(counts(&mut conn, 1).await, (65, 5, 2, 2, 0));
    assert!(!close_expired(&mut conn, 1).await);

    // Historical fixture: a batch accepted before TTL, still queued at
    // expiry. This inserts a trusted witness, not a bypass in append().
    issue_page(&mut conn, 2, true).await;
    sqlx::query(
        "INSERT INTO fn_batch(page,batch,request,rendered,viewed,clicked,accepted_at)
         SELECT id,1,$1,$2::text::bit(128),$2::text::bit(128),B'0'::bit(128),
           issued_at+interval '2 seconds' FROM fn_page WHERE id=2",
    )
    .bind(payload([high, high, 0]))
    .bind(wire(high))
    .execute(&mut conn)
    .await
    .unwrap();
    assert_eq!(append(&mut conn, 2, 2, a, mask).await, Ack::Expired);
    assert!(!close_expired(&mut conn, 2).await);
    let mut tx = conn.begin().await.unwrap();
    assert!(project(&mut tx, 2).await);
    tx.commit().await.unwrap();
    assert!(close_expired(&mut conn, 2).await);
    assert!(!close_expired(&mut conn, 2).await);
    assert_eq!(counts(&mut conn, 2).await, (65, 1, 1, 0, 64));
    let slots: Vec<(i32, i32, i32, i32)> = sqlx::query_as(
        "SELECT slot,rendered,viewed,clicked FROM fn_count WHERE page=1 ORDER BY slot",
    )
    .fetch_all(&mut conn)
    .await
    .unwrap();
    for (slot, rendered, viewed, clicked) in slots {
        assert_eq!(rendered, i32::from(matches!(slot, 0..=3 | 64)));
        assert_eq!(viewed, i32::from(matches!(slot, 1 | 64)));
        assert_eq!(clicked, i32::from(matches!(slot, 2 | 64)));
    }
    let timestamps_ok: bool = sqlx::query_scalar(
        "SELECT bool_and(b.accepted_at>=p.issued_at AND b.accepted_at<p.expires_at)
         FROM fn_batch b JOIN fn_page p ON p.id=b.page",
    )
    .fetch_one(&mut conn)
    .await
    .unwrap();
    assert!(timestamps_ok);
    for statement in [
        "DROP TABLE pg_temp.fn_count",
        "DROP TABLE pg_temp.fn_batch",
        "DROP TABLE pg_temp.fn_page",
    ] {
        sqlx::query(sqlx::AssertSqlSafe(statement))
            .execute(&mut conn)
            .await
            .unwrap();
    }
    conn.close().await.unwrap();
    evidence("FLOW_NEXT_JOURNAL_OK pages=2 slots=130 rollback=true expiry=true");
    recovery::compare(f).await;
}
