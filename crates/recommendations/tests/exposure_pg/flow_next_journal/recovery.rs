//! Logged relations in a private disposable schema. Test actual independent
//! connections and backend termination, not a PostgreSQL server/power restart.
use super::*;

async fn scope(conn: &mut PgConnection, schema: &str) {
    // Only the generated fixture schema is in the search path.
    sqlx::query("SELECT set_config('search_path',$1,false)")
        .bind(schema)
        .execute(&mut *conn)
        .await
        .unwrap();
    let actual: String = sqlx::query_scalar("SELECT current_schema()::text")
        .fetch_one(&mut *conn)
        .await
        .unwrap();
    assert_eq!(actual, schema);
    for command in [
        "SET statement_timeout='5s'",
        "SET lock_timeout='3s'",
        "SET synchronous_commit=on",
    ] {
        sqlx::query(sqlx::AssertSqlSafe(command))
            .execute(&mut *conn)
            .await
            .unwrap();
    }
}

pub(super) async fn app(schema: &str) -> PgConnection {
    let url = current_analytics::url("TEST_DATABASE_URL", "tor_app");
    let mut conn = PgConnection::connect(&url).await.unwrap();
    let identity: (String, String) =
        sqlx::query_as("SELECT current_database()::text,current_user::text")
            .fetch_one(&mut conn)
            .await
            .unwrap();
    assert_eq!(identity.0, "tor_ci");
    assert_eq!(identity.1, "tor_app");
    scope(&mut conn, schema).await;
    let create: bool = sqlx::query_scalar("SELECT has_schema_privilege($1,'CREATE')")
        .bind(schema)
        .fetch_one(&mut conn)
        .await
        .unwrap();
    assert!(!create);
    conn
}

async fn claim(tx: &mut Transaction<'_, Postgres>) -> Option<i64> {
    // Lock the page before its receipt. A locked page does not prevent
    // another worker from projecting a different page. No global cursor
    // may skip a transaction that has not committed yet.
    sqlx::query_scalar(
        "SELECT p.id FROM fn_page p WHERE NOT p.closed
         AND EXISTS(SELECT 1 FROM fn_batch b WHERE b.page=p.id AND NOT b.applied)
         ORDER BY p.id LIMIT 1 FOR UPDATE OF p SKIP LOCKED",
    )
    .fetch_optional(&mut **tx)
    .await
    .unwrap()
}

async fn next(conn: &mut PgConnection) -> Option<i64> {
    let mut tx = conn.begin().await.unwrap();
    let page = claim(&mut tx).await;
    if let Some(page) = page {
        assert!(project(&mut tx, page).await);
    }
    tx.commit().await.unwrap();
    page
}

pub(super) async fn compare(f: &Fixture) {
    assert!(f.actor > 0);
    let schema = format!("fn_recovery_{}", f.actor);
    let mut owner = f.flow_next_owner().await;
    // The identifier consists exclusively of a fixed prefix and a positive
    // fixture-owned numeric ID. Never reuse an existing schema.
    sqlx::query(sqlx::AssertSqlSafe(format!("CREATE SCHEMA {schema}")))
        .execute(&mut owner)
        .await
        .unwrap();
    scope(&mut owner, &schema).await;
    install(&mut owner, false).await;
    sqlx::query("CREATE INDEX ON fn_batch(page,batch) WHERE NOT applied")
        .execute(&mut owner)
        .await
        .unwrap();
    for grant in [
        format!("GRANT USAGE ON SCHEMA {schema} TO tor_app"),
        format!("GRANT SELECT,INSERT,UPDATE ON ALL TABLES IN SCHEMA {schema} TO tor_app"),
    ] {
        sqlx::query(sqlx::AssertSqlSafe(grant))
            .execute(&mut owner)
            .await
            .unwrap();
    }
    let logged: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pg_class c JOIN pg_namespace n ON n.oid=c.relnamespace
         WHERE n.nspname=$1 AND c.relname IN ('fn_page','fn_batch','fn_count')
           AND c.relpersistence='p' AND c.relkind='r'",
    )
    .bind(&schema)
    .fetch_one(&mut owner)
    .await
    .unwrap();
    assert_eq!(logged, 3);
    let fsync: String = sqlx::query_scalar("SHOW fsync")
        .fetch_one(&mut owner)
        .await
        .unwrap();
    assert_eq!(fsync, "on");

    let high = 1_u128 << 64;
    let allowed = high | 15;
    let a = [1, high | 2, 4];
    let b = [8, 2, high];
    let c = [0, high, 0];
    let mut writer = app(&schema).await;
    issue_page(&mut writer, 1, false).await;
    issue_page(&mut writer, 2, false).await;
    assert_eq!(append(&mut writer, 1, 1, a, allowed).await, Ack::Stored(a));
    assert_eq!(append(&mut writer, 1, 2, b, allowed).await, Ack::Stored(b));
    assert_eq!(append(&mut writer, 2, 1, c, allowed).await, Ack::Stored(c));
    writer.close().await.unwrap();

    let mut first = app(&schema).await;
    let mut second = app(&schema).await;
    assert_eq!(append(&mut first, 1, 1, a, 0).await, Ack::Existing(a));
    assert_eq!(append(&mut first, 1, 1, b, allowed).await, Ack::Conflict);
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut first)
        .await
        .unwrap();
    let mut left = first.begin().await.unwrap();
    let mut right = second.begin().await.unwrap();
    assert_eq!(claim(&mut left).await, Some(1));
    assert_eq!(claim(&mut right).await, Some(2));
    assert!(project(&mut left, 1).await);
    assert!(project(&mut right, 2).await);
    right.commit().await.unwrap();
    assert_eq!(counts(&mut second, 2).await, (65, 1, 1, 0, 0));
    assert_eq!(counts(&mut second, 1).await, (65, 0, 0, 0, 0));

    // Terminate only the backend opened above for this test, while its
    // projection transaction is uncommitted. No superuser or server stop.
    let terminated: bool = sqlx::query_scalar(
        "SELECT pg_terminate_backend(pid,2000) FROM pg_stat_activity
         WHERE pid=$1 AND pid<>pg_backend_pid()
           AND datname=current_database() AND usename=current_user",
    )
    .bind(pid)
    .fetch_one(&mut second)
    .await
    .unwrap();
    assert!(terminated);
    drop(left);
    drop(first);

    let mut first = app(&schema).await;
    assert_eq!(counts(&mut first, 1).await, (65, 0, 0, 0, 0));
    assert_eq!(next(&mut first).await, Some(1));
    assert_eq!(next(&mut second).await, Some(1));
    assert_eq!(next(&mut first).await, None);
    assert_eq!(counts(&mut second, 1).await, (65, 5, 2, 2, 0));

    // Concurrent identical submissions produce one stored receipt.
    let (a1, a2) = tokio::join!(
        append(&mut first, 1, 3, a, allowed),
        append(&mut second, 1, 3, a, allowed)
    );
    assert!(
        (a1 == Ack::Stored(a) && a2 == Ack::Existing(a))
            || (a2 == Ack::Stored(a) && a1 == Ack::Existing(a))
    );
    assert_eq!(next(&mut first).await, Some(1));
    first.close().await.unwrap();
    second.close().await.unwrap();

    let mut observer = app(&schema).await;
    assert_eq!(next(&mut observer).await, None);
    assert_eq!(counts(&mut observer, 1).await, (65, 5, 2, 2, 0));
    assert_eq!(counts(&mut observer, 2).await, (65, 1, 1, 0, 0));
    let receipts: (i64, i64) =
        sqlx::query_as("SELECT count(*),count(*) FILTER(WHERE applied) FROM fn_batch")
            .fetch_one(&mut observer)
            .await
            .unwrap();
    assert_eq!(receipts, (4, 4));
    projection::compare(&mut observer).await;
    observer.close().await.unwrap();
    integrated::compare(f, &mut owner, &schema).await;
    retention::compare(&schema).await;
    retention::compare_reuse(&mut owner, &schema).await;

    // Explicit cleanup of just the created relations, without CASCADE.
    for statement in [
        "DROP TABLE fn_final",
        "DROP TABLE fn_capacity",
        "DROP TABLE fn_witness",
        "DROP TABLE fn_count",
        "DROP TABLE fn_batch",
        "DROP TABLE fn_page",
    ] {
        sqlx::query(sqlx::AssertSqlSafe(statement))
            .execute(&mut owner)
            .await
            .unwrap();
    }
    sqlx::query(sqlx::AssertSqlSafe(format!("DROP SCHEMA {schema}")))
        .execute(&mut owner)
        .await
        .unwrap();
    owner.close().await.unwrap();
    evidence("FLOW_NEXT_RECOVERY_OK logged=3 pages=2 receipts=4 parallel=true backend_loss=true");
}
