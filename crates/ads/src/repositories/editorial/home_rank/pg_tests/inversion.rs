//! Diagnostic gate: reproduce the old related-book write order with actual FKs.
//! This is an expected failure of the current locking design, not merge approval.
use super::concurrency::{pid, wait_for_block};
use super::*;

async fn begin(pool: &PgPool, book: i64) -> Transaction<'static, Postgres> {
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("SET LOCAL lock_timeout='8s'")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("SET LOCAL statement_timeout='10s'")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("SELECT id FROM books WHERE id=$1 FOR UPDATE")
        .bind(book)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    tx
}

async fn audience(tx: &mut Transaction<'_, Postgres>, book: i64) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO book_recommendation_audiences(book_id,audience,revision)
         VALUES($1,'general',1) ON CONFLICT(book_id) DO UPDATE
         SET audience=excluded.audience,revision=excluded.revision,updated_at=now()",
    )
    .bind(book)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn finish(tx: Transaction<'_, Postgres>, result: Result<(), sqlx::Error>) -> bool {
    match result {
        Ok(()) => {
            tx.commit().await.unwrap();
            true
        }
        Err(error) => {
            assert_eq!(
                error.as_database_error().and_then(|e| e.code()).as_deref(),
                Some("40P01"),
                "only an actual deadlock is the expected diagnostic failure"
            );
            tx.rollback().await.unwrap();
            false
        }
    }
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL 18 tor_ci"]
async fn home_rank_pg_related_book_inversion_reproduced() {
    let fixture = Fixture::new().await;
    let ids: Vec<i64> = sqlx::query_scalar(
        "SELECT id FROM books WHERE id=ANY($1::bigint[]) AND access_level='basic'
         ORDER BY id LIMIT 2",
    )
    .bind(&fixture.ids)
    .fetch_all(&fixture.pool)
    .await
    .unwrap();
    let (a, b) = (ids[0], ids[1]);
    let before = fixture.revision().await;
    let mut first = begin(&fixture.pool, a).await;
    let mut second = begin(&fixture.pool, b).await;
    let first_pid = pid(&mut first).await;
    let second_pid = pid(&mut second).await;
    audience(&mut first, a).await.unwrap();
    // T2 holds B's FOR UPDATE lock and now waits for T1's epoch.
    let pending = tokio::spawn(async move {
        let result = audience(&mut second, b).await;
        finish(second, result).await
    });
    wait_for_block(&fixture.pool, second_pid, first_pid).await;

    // T1's real relation FK needs a key-share lock on B, closing the cycle.
    let result = sqlx::query(
        "INSERT INTO book_recommendation_relations(book_id,related_book_id)
         VALUES($1,$2)",
    )
    .bind(a)
    .bind(b)
    .execute(&mut *first)
    .await
    .map(|_| ());
    let first_committed = finish(first, result).await;
    let second_committed = tokio::time::timeout(Duration::from_secs(12), pending)
        .await
        .expect("deadlock resolution deadline")
        .unwrap();
    assert_ne!(
        first_committed, second_committed,
        "exactly one writer must abort"
    );
    assert_eq!(fixture.revision().await, before + 1);

    // Check full rollback of the deadlock victim, not just SQLSTATE.
    let persisted: Vec<i64> = sqlx::query_scalar(
        "SELECT book_id FROM book_recommendation_audiences
         WHERE book_id=ANY($1::bigint[]) ORDER BY book_id",
    )
    .bind(&ids)
    .fetch_all(&fixture.pool)
    .await
    .unwrap();
    assert_eq!(persisted, vec![if first_committed { a } else { b }]);
    let relation: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM book_recommendation_relations
         WHERE book_id=$1 AND related_book_id=$2)",
    )
    .bind(a)
    .bind(b)
    .fetch_one(&fixture.pool)
    .await
    .unwrap();
    assert_eq!(relation, first_committed);
    fixture.clean().await;
    println!("HOME_RANK_E1_FK_INVERSION_REPRODUCED_40P01");
}
