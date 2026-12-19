//! Real PostgreSQL lock contention against the operator migrator's pool.
use super::{harness::Fixture, TestResult};
use std::time::Duration;
use tor_migrations::repositories::migration_pool_options;

pub async fn assert_session_budget(fixture: &Fixture) -> TestResult {
    // Fixture::new already checks the disposable loopback database and role.
    let guarded = migration_pool_options()
        .connect_with(fixture.options.clone())
        .await?;
    let settings: (i32, i32) = sqlx::query_as(
        "SELECT (SELECT setting::integer FROM pg_settings WHERE name='lock_timeout'),
                (SELECT setting::integer FROM pg_settings WHERE name='statement_timeout')",
    )
    .fetch_one(&guarded)
    .await?;
    assert_eq!(settings, (2_000, 300_000));

    let mut reader = fixture.pool.begin().await?;
    sqlx::query("LOCK TABLE public.books IN ACCESS SHARE MODE")
        .execute(&mut *reader)
        .await?;
    let mut migration = guarded.begin().await?;
    let ddl = "ALTER TABLE public.books ADD COLUMN mig_safety_probe boolean";
    let error = tokio::time::timeout(
        Duration::from_secs(15),
        sqlx::query(ddl).execute(&mut *migration),
    )
    .await?
    .expect_err("migration DDL must not wait indefinitely for an active reader");
    assert_eq!(
        error.as_database_error().and_then(|e| e.code()).as_deref(),
        Some("55P03"),
        "expected PostgreSQL lock timeout, not an outer cancellation"
    );
    migration.rollback().await?;
    reader.rollback().await?;

    // Releasing the reader allows a later bounded attempt. Roll back the
    // disposable probe itself; neither the fixture schema nor ledger changes.
    let mut retry = guarded.begin().await?;
    sqlx::query(ddl).execute(&mut *retry).await?;
    retry.rollback().await?;
    let absent: bool = sqlx::query_scalar(
        "SELECT NOT EXISTS(SELECT 1 FROM information_schema.columns
         WHERE table_schema='public' AND table_name='books' AND column_name='mig_safety_probe')",
    )
    .fetch_one(&guarded)
    .await?;
    assert!(absent);
    guarded.close().await;
    Ok(())
}
