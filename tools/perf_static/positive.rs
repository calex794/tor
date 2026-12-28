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

async fn async_costs(pool: &PgPool, lock: &Mutex, ids: Vec<i64>, config: &Config) {
    let _ = reqwest::Client::new();
    let _ = reqwest::Client::builder().build();
    let _ = reqwest::get("https://example.invalid").await;
    let _ = aws_sdk_s3::Client::new(config);
    let _guard = lock.lock().unwrap();
    async {
        let _guard = lock.lock().expect("lock");
    }.await;
    for id in ids {
        let tx = pool.begin().await;
        tokio::task::spawn_blocking(move || compute(id)).await;
        consume(tx);
    }
    loop {
        ::tokio::task::spawn_blocking(|| compute(1));
        break;
    }
}
