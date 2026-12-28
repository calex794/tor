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

fn initialize_client_and_lock(lock: &Mutex, config: &Config) {
    let _client = reqwest::Client::new();
    let _store = aws_sdk_s3::Client::from_conf(config);
    let _guard = lock.lock().unwrap();
}
async fn reuse_and_offload(pool: &PgPool, client: &Client, lock: &Mutex, ids: Vec<i64>) {
    let _client = client.clone();
    let _ = client.get("https://example.invalid").send().await;
    let tx = pool.begin().await;
    consume(tx);
    let _guard = lock.lock().await;
    let _ = response.status().unwrap();
    for id in ids {
        let _ = item.begin();
        let closure = move || {
            tokio::task::spawn_blocking(move || compute(id));
            let _guard = lock.lock().unwrap();
            let _client = reqwest::ClientBuilder::new();
        };
        consume(closure);
    }
    tokio::task::spawn_blocking(move || {
        let _guard = lock.lock().expect("lock");
        let _client = reqwest::Client::new();
    }).await;
}
