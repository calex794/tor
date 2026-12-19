//! Exact production projector SQL under a deliberately killed test backend.
use sqlx::PgPool;
use std::{future::Future, time::Duration};

pub(super) async fn assert_crash_recovery<E>(
    pool: &PgPool,
    lock_sql: &'static str,
    snapshot_sql: &'static str,
    project_sql: &'static str,
    blocked: impl Future<Output = Result<bool, E>>,
) {
    // All callers already use the isolated serial tor_ci commerce fixtures.
    let database: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(database, "tor_ci");

    let mut tx = pool.begin().await.unwrap();
    let _: i16 = sqlx::query_scalar(lock_sql)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    let before: (i64, String) = sqlx::query_as(snapshot_sql)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    assert!(before.0 > 0, "fixture must have real unprojected postings");
    assert!(
        matches!(
            tokio::time::timeout(Duration::from_secs(2), blocked).await,
            Ok(Err(_))
        ),
        "second worker must refuse a held projection lock"
    );

    let removed: i64 = sqlx::query_scalar(project_sql)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    let partial: (i64, String) = sqlx::query_as(snapshot_sql)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    assert!(removed > 0);
    assert_eq!(partial.0, before.0 - removed);
    assert_ne!(partial.1, before.1);

    // Independent reader cannot see the uncommitted daily updates or deletes.
    let outside: (i64, String) = sqlx::query_as(snapshot_sql).fetch_one(pool).await.unwrap();
    assert_eq!(outside, before);
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    // Terminate only this test-owned backend, after SQL but before COMMIT.
    let killed: bool = sqlx::query_scalar("SELECT pg_terminate_backend($1, 2000)")
        .bind(pid)
        .fetch_one(pool)
        .await
        .unwrap();
    assert!(killed, "test projector backend did not terminate");
    drop(tx);
    let recovered: (i64, String) = sqlx::query_as(snapshot_sql).fetch_one(pool).await.unwrap();
    assert_eq!(recovered, before, "crash must roll back both sides");
}
