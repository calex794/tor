//! Accelerated logged-table reuse probe; not a real TTL or autovacuum soak.
use super::*;

const CYCLES: i64 = 12;
const PAGES: i64 = 32;

pub(super) async fn compare(owner: &mut PgConnection, schema: &str) {
    let mut conn = recovery::app(schema).await;
    let baseline = total(&mut conn).await;
    let start_bytes = physical(&mut conn).await;
    let mut max_bytes = start_bytes;
    for cycle in 0..CYCLES {
        let start = 10_000 + cycle * PAGES;
        for page in start..start + PAGES {
            historical(&mut conn, page).await;
            finish(&mut conn, page).await;
        }
        let filled_bytes = physical(&mut conn).await;
        for _ in 0..PAGES / 16 {
            let mut tx = conn.begin().await.unwrap();
            assert_eq!(reap(&mut tx, 16).await.len(), 16);
            tx.commit().await.unwrap();
        }
        let mut tx = conn.begin().await.unwrap();
        assert!(reap(&mut tx, 16).await.is_empty());
        tx.commit().await.unwrap();
        let cleared_bytes = physical(&mut conn).await;
        // Run regular VACUUM as the fixture owner, outside a transaction.
        // Never VACUUM FULL, truncate or touch installed relations.
        for statement in [
            "VACUUM (ANALYZE, TRUNCATE FALSE) fn_page",
            "VACUUM (ANALYZE, TRUNCATE FALSE) fn_batch",
            "VACUUM (ANALYZE, TRUNCATE FALSE) fn_count",
            "VACUUM (ANALYZE, TRUNCATE FALSE) fn_witness",
            "VACUUM (ANALYZE, TRUNCATE FALSE) fn_final",
        ] {
            sqlx::query(sqlx::AssertSqlSafe(statement))
                .execute(&mut *owner)
                .await
                .unwrap();
        }
        let vacuumed_bytes = physical(&mut conn).await;
        max_bytes = max_bytes
            .max(filled_bytes)
            .max(cleared_bytes)
            .max(vacuumed_bytes);
        let done = (cycle + 1) * PAGES;
        assert_eq!(
            total(&mut conn).await,
            (
                baseline.0 + done * 65,
                baseline.1 + done,
                baseline.2 + done,
                baseline.3,
                baseline.4 + done * 64,
            )
        );
        let residual: i64 = sqlx::query_scalar(
            "SELECT (SELECT count(*) FROM fn_page WHERE id>=10000)
              +(SELECT count(*) FROM fn_batch WHERE page>=10000)
              +(SELECT count(*) FROM fn_count WHERE page>=10000)
              +(SELECT count(*) FROM fn_witness WHERE page>=10000)",
        )
        .fetch_one(&mut conn)
        .await
        .unwrap();
        assert_eq!(residual, 0);
        evidence(&format!(
            "FLOW_NEXT_REUSE_SAMPLE cycle={} pages={done} filled_bytes={filled_bytes} cleared_bytes={cleared_bytes} vacuumed_bytes={vacuumed_bytes}",
            cycle + 1
        ));
    }
    let end_bytes = physical(&mut conn).await;
    evidence(&format!(
        "FLOW_NEXT_REUSE_COUNTS_OK cycles={CYCLES} pages={} start_bytes={start_bytes} sampled_max_bytes={max_bytes} end_bytes={end_bytes}",
        CYCLES * PAGES
    ));
    conn.close().await.unwrap();
}
