// Parsed only; never built or executed.
async fn fetch_book(pool: &PgPool, id: i64) {
    sqlx::query("SELECT id FROM books WHERE id = $1").bind(id).fetch_one(pool).await;
}
async fn read_object(store: &Store, id: i64) {
    store.get_verified(&id).await;
}
async fn loop_calls(pool: &PgPool, store: &Store, ids: Vec<i64>) {
    for id in ids {
        fetch_book(pool, id).await;
        read_object(store, id).await;
        sqlx::query("SELECT id FROM books").fetch_one(pool).await;
    }
    for row in sqlx::query("SELECT id FROM books").fetch_all(pool).await.unwrap() {
        consume(row);
    }
}
#[cfg(test)]
mod tests {
    async fn fake(pool: &PgPool, ids: Vec<i64>) {
        for id in ids {
            sqlx::query("SELECT id FROM books").fetch_one(pool).await;
        }
    }
}
#[tokio::test]
async fn fixture_test() {
    unrelated().await;
}
