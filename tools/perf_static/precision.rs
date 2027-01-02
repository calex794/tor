// Parsed by both pinned analyzers; never compiled or executed.
async fn blocking() {
    std::thread::sleep(std::time::Duration::from_secs(1)); // precision:explicit_std_candidate
}
async fn n_plus_one(pool: &PgPool, ids: Vec<i32>) {
    for id in ids {
        let _ = sqlx::query("SELECT id FROM books WHERE id = $1 AND title = $2")
            .bind(id) // precision:sqlx_builder_bind
            .bind("title") // precision:sqlx_builder_bind
            .fetch_one(pool).await;
    }
}
async fn collisions(pool: &PgPool, other: &Other, response: &Response) {
    let _ = other.bind(1); // precision:unresolved_async
    let _ = std::process::Command::new("example").status(); // precision:unresolved_async
    let _ = response.status(); // precision:unresolved_async
    let _ = tokio::spawn(async {}); // precision:unresolved_async
    let _ = sqlx::query("SELECT 1").fetch_one(pool).await.unwrap().bind(1); // precision:unresolved_async
    let _ = sqlx::query_as::<_, (i64,)>("SELECT 1").bind(1); // precision:sqlx_builder_bind
}
