//! Independent reference models for retained anonymous counters and coverage.
// SQLx test-only clock lives in the disposable fixture schema, never public.
use super::{checked_url, filter, Fixture, PgConnectOptions, PgPool, PgPoolOptions};
use std::str::FromStr;

#[path = "oracle/aggregates.rs"]
mod aggregates;
#[path = "oracle/health.rs"]
mod health;

const ANCHOR: i64 = 1_800_000_000;
const HOUR: i64 = 3_600;

async fn fixed_reader(f: &Fixture) -> PgPool {
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "CREATE FUNCTION {}.now() RETURNS timestamptz LANGUAGE sql STABLE
         AS 'SELECT to_timestamp(1800001800)'",
        f.schema
    )))
    .execute(&f.owner)
    .await
    .unwrap();
    let options = PgConnectOptions::from_str(&checked_url("TEST_DATABASE_URL", "tor_app"))
        .unwrap()
        .options([
            ("search_path", format!("{},pg_catalog,public", f.schema)),
            ("timezone", "Asia/Kathmandu".to_owned()),
            ("default_transaction_read_only", "on".to_owned()),
        ]);
    let pool = PgPoolOptions::new()
        .max_connections(2)
        .connect_with(options)
        .await
        .unwrap();
    let now: i64 = sqlx::query_scalar("SELECT extract(epoch FROM now())::bigint")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(now, ANCHOR + 1800);
    pool
}
