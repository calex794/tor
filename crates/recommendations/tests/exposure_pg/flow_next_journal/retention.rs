//! Bounded reclamation of finalized evidence. Historical test clock, not a
//! claim of steady-state physical disk usage or production retention policy.
use super::*;

#[path = "reuse.rs"]
mod reuse;
#[path = "soak.rs"]
mod soak;

pub(super) async fn compare_reuse(owner: &mut PgConnection, schema: &str) {
    reuse::compare(owner, schema).await;
    if std::env::var("TOR_CI_FLOW_NEXT_TTL_SOAK").as_deref() == Ok("1") {
        soak::compare(schema).await;
    }
}

pub(super) async fn install(owner: &mut PgConnection) {
    for statement in [
        "CREATE TABLE fn_final (
           singleton boolean PRIMARY KEY CHECK(singleton),
           opportunities bigint NOT NULL, rendered bigint NOT NULL, viewed bigint NOT NULL,
           clicked bigint NOT NULL, unseen bigint NOT NULL
         )",
        "INSERT INTO fn_final VALUES(true,0,0,0,0,0)",
        "GRANT SELECT,INSERT,UPDATE ON fn_final TO tor_app",
        "GRANT DELETE ON fn_count,fn_batch,fn_witness,fn_page TO tor_app",
    ] {
        sqlx::query(sqlx::AssertSqlSafe(statement))
            .execute(&mut *owner)
            .await
            .unwrap();
    }
}

// One transaction folds final counts into a fixed test cohort and deletes only
// closed, expired pages whose accepted receipts are fully projected.
pub(super) async fn reap(tx: &mut Transaction<'_, Postgres>, limit: i64) -> Vec<i64> {
    assert!((1..=16).contains(&limit));
    let pages: Vec<i64> = sqlx::query_scalar(
        "SELECT p.id FROM fn_page p WHERE p.id>=1000 AND p.closed
           AND p.expires_at<=clock_timestamp()-interval '30 seconds'
           AND NOT EXISTS(SELECT 1 FROM fn_batch b WHERE b.page=p.id AND NOT b.applied)
         ORDER BY p.expires_at,p.id LIMIT $1 FOR UPDATE OF p SKIP LOCKED",
    )
    .bind(limit)
    .fetch_all(&mut **tx)
    .await
    .unwrap();
    for page in &pages {
        sqlx::query(
            "UPDATE fn_final SET opportunities=fn_final.opportunities+s.o,
               rendered=fn_final.rendered+s.r,viewed=fn_final.viewed+s.v,
               clicked=fn_final.clicked+s.c,unseen=fn_final.unseen+s.u
             FROM (SELECT sum(opportunities) o,sum(rendered) r,sum(viewed) v,
               sum(clicked) c,sum(unseen) u FROM fn_count WHERE page=$1) s",
        )
        .bind(page)
        .execute(&mut **tx)
        .await
        .unwrap();
        for statement in [
            "DELETE FROM fn_count WHERE page=$1",
            "DELETE FROM fn_batch WHERE page=$1",
            "DELETE FROM fn_witness WHERE page=$1",
            "DELETE FROM fn_page WHERE id=$1",
        ] {
            sqlx::query(sqlx::AssertSqlSafe(statement))
                .bind(page)
                .execute(&mut **tx)
                .await
                .unwrap();
        }
    }
    pages
}

async fn historical(conn: &mut PgConnection, page: i64) {
    issue_page(conn, page, true).await;
    let high = 1_u128 << 64;
    // Historical fixture witness: accepted before expiry, pending now.
    sqlx::query(
        "INSERT INTO fn_batch(page,batch,request,rendered,viewed,clicked,accepted_at)
         SELECT id,1,$1,$2::text::bit(128),$2::text::bit(128),B'0'::bit(128),
           issued_at+interval '2 seconds' FROM fn_page WHERE id=$3",
    )
    .bind(payload([high, high, 0]))
    .bind(wire(high))
    .bind(page)
    .execute(&mut *conn)
    .await
    .unwrap();
}

async fn finish(conn: &mut PgConnection, page: i64) {
    assert!(!close_expired(conn, page).await);
    let mut tx = conn.begin().await.unwrap();
    assert!(project(&mut tx, page).await);
    tx.commit().await.unwrap();
    assert!(close_expired(conn, page).await);
}

async fn total(conn: &mut PgConnection) -> (i64, i64, i64, i64, i64) {
    sqlx::query_as("SELECT opportunities,rendered,viewed,clicked,unseen FROM fn_final")
        .fetch_one(&mut *conn)
        .await
        .unwrap()
}

async fn physical(conn: &mut PgConnection) -> i64 {
    sqlx::query_scalar(
        "SELECT pg_total_relation_size('fn_page')+pg_total_relation_size('fn_batch')
         +pg_total_relation_size('fn_count')+pg_total_relation_size('fn_witness')
         +pg_total_relation_size('fn_final')",
    )
    .fetch_one(&mut *conn)
    .await
    .unwrap()
}

pub(super) async fn compare(schema: &str) {
    let mut conn = recovery::app(schema).await;
    let baseline = total(&mut conn).await;
    assert_eq!(baseline, (65, 0, 0, 0, 65));
    let start_bytes = physical(&mut conn).await;
    let mut peak_bytes = start_bytes;
    historical(&mut conn, 1999).await;
    for cycle in 0..8 {
        for page in 2000 + cycle * 8..2008 + cycle * 8 {
            historical(&mut conn, page).await;
            finish(&mut conn, page).await;
        }
        peak_bytes = peak_bytes.max(physical(&mut conn).await);
        let before = total(&mut conn).await;
        let mut tx = conn.begin().await.unwrap();
        assert_eq!(reap(&mut tx, 3).await.len(), 3);
        tx.rollback().await.unwrap();
        assert_eq!(total(&mut conn).await, before);
        for expected in [3, 3, 2, 0] {
            let mut tx = conn.begin().await.unwrap();
            assert_eq!(reap(&mut tx, 3).await.len(), expected);
            tx.commit().await.unwrap();
        }
        let remaining: i64 = sqlx::query_scalar("SELECT count(*) FROM fn_page WHERE id>=1999")
            .fetch_one(&mut conn)
            .await
            .unwrap();
        assert_eq!(remaining, 1);
        assert_eq!(counts(&mut conn, 1999).await, (65, 0, 0, 0, 0));
    }
    finish(&mut conn, 1999).await;
    let mut tx = conn.begin().await.unwrap();
    assert_eq!(reap(&mut tx, 3).await, vec![1999]);
    tx.commit().await.unwrap();
    assert_eq!(total(&mut conn).await, (4290, 65, 65, 0, 4225));
    let residual: i64 = sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM fn_page WHERE id>=1999)
          +(SELECT count(*) FROM fn_batch WHERE page>=1999)
          +(SELECT count(*) FROM fn_count WHERE page>=1999)",
    )
    .fetch_one(&mut conn)
    .await
    .unwrap();
    assert_eq!(residual, 0);
    let end_bytes = physical(&mut conn).await;
    evidence(&format!(
        "FLOW_NEXT_RETENTION_OK cycles=8 finalized_pages=66 opportunities=4290 pending_preserved=true rollback=true residual=0 start_bytes={start_bytes} peak_bytes={peak_bytes} end_bytes={end_bytes}"
    ));
    conn.close().await.unwrap();
}
