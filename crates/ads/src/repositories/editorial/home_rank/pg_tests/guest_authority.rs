//! The new guest scan must preserve the live authority, not merely its speed.
use super::*;
use crate::repositories::editorial::visibility::{GUEST_HOME_VISIBLE_CTE, VISIBLE_CTE};

type GuestRow = (i64, String, Option<i64>, Vec<String>, Vec<String>, Vec<String>);

#[tokio::test]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn guest_home_indexed_candidates_keep_exact_live_authority() {
    let f = Fixture::new().await;
    sqlx::query("UPDATE books SET admin_hold=true WHERE id=$1")
        .bind(f.ids[5])
        .execute(&f.pool)
        .await
        .unwrap();
    let mut tx = begin_read(&f.pool).await.unwrap();
    let mut baseline = Vec::new();
    for cte in [VISIBLE_CTE, GUEST_HOME_VISIBLE_CTE] {
        let sql = format!(
            "{cte} SELECT id,title,owner_user_id,genres,tags,fandoms
             FROM visible WHERE id=ANY($3::bigint[]) ORDER BY id"
        );
        let rows: Vec<GuestRow> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
            .bind(None::<i64>)
            .bind(None::<&[u8]>)
            .bind(&f.ids)
            .fetch_all(&mut *tx)
            .await
            .unwrap();
        assert!(!rows.is_empty());
        assert!(rows.iter().all(|row| row.0 != f.ids[5]));
        if baseline.is_empty() {
            baseline = rows;
        } else {
            assert_eq!(rows, baseline);
        }
    }
    tx.commit().await.unwrap();
    f.clean().await;
}
