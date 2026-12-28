//! Independent checks over the actual RIL writer and HTML report ports.
use super::observed::Fixture;
use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use sqlx::PgPool;
use std::str::FromStr;

#[path = "html_oracle/counters.rs"]
mod counters;
#[path = "html_oracle/coverage.rs"]
mod coverage;

const HOUR: i64 = 3600;

async fn fixed_reader(f: &Fixture, anchor: i64) -> PgPool {
    let now = anchor + 1800;
    sqlx::query(sqlx::AssertSqlSafe(format!(
        "CREATE FUNCTION {}.now() RETURNS timestamptz LANGUAGE sql STABLE
         AS 'SELECT to_timestamp({now})'",
        f.schema
    )))
    .execute(&f.owner)
    .await
    .unwrap();
    let options = PgConnectOptions::from_str(&std::env::var("TEST_DATABASE_URL").unwrap())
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
    let identity: (String, String, i64) =
        sqlx::query_as("SELECT current_database(),current_user,extract(epoch FROM now())::bigint")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(identity, ("tor_ci".into(), "tor_app".into(), now));
    pool
}
