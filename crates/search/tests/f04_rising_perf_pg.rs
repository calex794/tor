//! Large synthetic workload only: actual F-04 repository SQL with EXPLAIN.
// SQLx 0.9 test SQL audit: EXPLAIN wraps the fixed production SQL constant.
//! C-verified provenance is tested separately via PgReadingSync in f04_rising_pg.
use std::time::{Duration, Instant};

use sqlx::PgPool;
use tor_search::{
    repositories::showcases::{
        PERIOD_POPULARITY_LAST_SEEN_SQL, PERIOD_POPULARITY_REFERENCE_SQL, PgShowcases,
        RISING_SHOWCASE_SQL,
    },
    services::showcases::RisingShowcases,
};

#[tokio::test]
#[ignore = "only isolated F-02 100k PostgreSQL job, after f04_rising_seed.sql"]
async fn f_04_rising_plan_on_100k_books_and_100k_completions() {
    let url = std::env::var("TEST_DATABASE_URL").expect("disposable PostgreSQL");
    let pool = PgPool::connect(&url).await.expect("connect PostgreSQL");
    let database: String = sqlx::query_scalar("SELECT current_database()")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(database, "tor_ci", "never profile on retained/live data");
    let (book_rows, completions): (i64, i64) = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM books),
                (SELECT COUNT(*) FROM reader_chapter_completions
                 WHERE user_id BETWEEN 9000001 AND 9005000)",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert!(book_rows >= 100_000, "must profile large catalogue");
    assert_eq!(
        completions, 100_000,
        "must profile real-scale completion table"
    );

    // Explain the literal production SQL, not a hand-maintained approximation.
    let plan_sql = format!("EXPLAIN (ANALYZE, BUFFERS) {RISING_SHOWCASE_SQL}");
    let plan: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(plan_sql))
        .bind(12_i64)
        .fetch_all(&pool)
        .await
        .expect("F04 exact SQL plan");
    println!(
        "F04_100K_EXPLAIN books={book_rows} completions={completions}\n{}",
        plan.join("\n")
    );
    assert!(plan.iter().any(|line| line.contains("Execution Time:")));
    let pg = PgShowcases::new(pool.clone());
    let shelf = RisingShowcases::new(&pg);
    let mut samples = Vec::with_capacity(20);
    for _ in 0..20 {
        let start = Instant::now();
        let selected = shelf.rising_free_readers(12).await.unwrap();
        samples.push(start.elapsed());
        assert_eq!(selected.len(), 12, "large book set must yield capped shelf");
    }
    samples.sort();
    let p50 = samples[9];
    let p95 = samples[18];
    let max = samples[19];
    println!(
        "F04_100K_LATENCY n=20 books={book_rows} completions={completions} p50_ms={} p95_ms={} max_ms={}",
        p50.as_millis(),
        p95.as_millis(),
        max.as_millis()
    );
    assert!(
        p95 < Duration::from_secs(2),
        "F04 unindexed/read-expensive query cannot load the home page"
    );
    // Same 100k canonical-shaped facts, same 20 book scopes and watermark.
    // These are offline builder measurements, not homepage latency gates.
    let ids: Vec<i64> =
        sqlx::query_scalar("SELECT id FROM books WHERE owner_user_id=9000000 ORDER BY id")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(ids.len(), 20);
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("SET LOCAL statement_timeout='30s'")
        .execute(&mut *tx)
        .await
        .unwrap();
    let until: i64 =
        sqlx::query_scalar("SELECT floor(extract(epoch FROM now())/3600)::bigint*3600")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
    type Counts = (i64, i64, i64, i64, i64);
    let expected: Vec<Counts> = ids.iter().map(|&id| (id, 0, 3334, 5000, 5000)).collect();
    for (label, sql) in [
        ("distinct", PERIOD_POPULARITY_REFERENCE_SQL),
        ("last_seen", PERIOD_POPULARITY_LAST_SEEN_SQL),
    ] {
        let plan: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
            "EXPLAIN (ANALYZE, BUFFERS) {sql}"
        )))
        .bind(until)
        .bind(&ids)
        .fetch_all(&mut *tx)
        .await
        .unwrap();
        assert!(plan.iter().any(|line| line.contains("Execution Time:")));
        println!("HOME_RANK_100K_PLAN {label}\n{}", plan.join("\n"));
        let mut samples = Vec::new();
        for _ in 0..5 {
            let start = Instant::now();
            let rows: Vec<Counts> = sqlx::query_as(sql)
                .bind(until)
                .bind(&ids)
                .fetch_all(&mut *tx)
                .await
                .unwrap();
            samples.push(start.elapsed().as_micros());
            assert_eq!(rows, expected);
        }
        samples.sort_unstable();
        println!(
            "HOME_RANK_100K_OK strategy={label} books=20 facts=100000 median_us={} max_us={}",
            samples[2], samples[4]
        );
    }
    tx.commit().await.unwrap();

}
