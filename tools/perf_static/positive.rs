// Parsed but never compiled or executed.
async fn examples(pool: &PgPool, store: &Store, client: &Client, ids: Vec<i64>) {
    for id in ids {
        sqlx::query("SELECT id FROM books WHERE id = $1").bind(id).fetch_one(pool).await;
        sqlx::query_as::<_, (i64, String)>("SELECT id,title FROM books").fetch_all(pool).await;
        store.get_verified(&id).await;
        client.get_object().bucket("test").key("sample").send().await;
        tokio::task::spawn(async move { work(id).await });
    }
    let (_tx, _rx) = tokio::sync::mpsc::unbounded_channel::<u32>();
    std::thread::sleep(std::time::Duration::from_secs(1));
    async { std::fs::read("example.txt"); }.await;
}
