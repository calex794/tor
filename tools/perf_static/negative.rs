// Parsed but never compiled or executed.
async fn examples(pool: &PgPool, store: &Store, ids: Vec<i64>) {
    let rows = sqlx::query("SELECT id FROM books WHERE id = ANY($1)")
        .bind(&ids).fetch_all(pool).await;
    store.get_verified(&ids).await;
    for row in rows {
        let q = query.bind(row.id);
        let status = response.status();
        let _ = q;
        let _ = status;
    }
    let (_tx, _rx) = tokio::sync::mpsc::channel::<u32>(1024);
    let (_tx, _rx) = std::sync::mpsc::channel::<u32>();
    tokio::spawn(async { work(1).await });
    tokio::task::spawn_blocking(move || {
        std::fs::read("example.txt");
        std::thread::sleep(std::time::Duration::from_secs(1));
    }).await;
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    let _ = "sqlx::query and std::thread::sleep are just string text";
}
fn synchronous() {
    std::fs::read("example.txt");
}
