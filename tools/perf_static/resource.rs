// Parsed only. Controls distinguish lexical scope from confirmed liveness.
async fn holding_transaction(pool: &PgPool, store: &Store) {
    let mut held_tx = pool.begin().await.unwrap();
    store.get_verified(&edition).await;
    held_tx.commit().await.unwrap();
}
async fn released_transaction(pool: &PgPool, store: &Store) {
    let mut released_tx = pool.begin().await.unwrap();
    released_tx.rollback().await.unwrap();
    store.get_verified(&edition).await;
}
async fn holding_sync_guard(lock: &Mutex) {
    let held_guard = lock.lock().unwrap();
    work().await;
    drop(held_guard);
    work().await;
}
async fn separate_scope(pool: &PgPool, store: &Store) {
    {
        let scoped_conn = pool.acquire().await.unwrap();
        use_sync(&scoped_conn);
    }
    store.get_verified(&edition).await;
}
async fn nested_future(pool: &PgPool, store: &Store) {
    let future_conn = pool.acquire().await.unwrap();
    let future = async {
        store.get_verified(&edition).await;
    };
    drop(future_conn);
    future.await;
}
async fn second_checkout(pool: &PgPool) {
    let first_conn = pool.acquire().await.unwrap();
    let second_conn = pool.acquire().await.unwrap();
    drop(second_conn);
    drop(first_conn);
}
async fn offload(pool: &PgPool) {
    let cpu_conn = pool.acquire().await.unwrap();
    tokio::task::spawn_blocking(|| compute()).await.unwrap();
    drop(cpu_conn);
}
async fn holding_async_guard(lock: &Mutex) {
    let async_guard = lock.lock().await;
    work().await;
    drop(async_guard);
}
async fn conditional_release(pool: &PgPool, store: &Store, skip: bool) {
    let branch_tx = pool.begin().await.unwrap();
    if skip {
        branch_tx.commit().await.unwrap();
        return;
    }
    store.get_verified(&edition).await;
    branch_tx.commit().await.unwrap();
}
async fn normal_sql(pool: &PgPool) {
    let mut sql_tx = pool.begin().await.unwrap();
    sqlx::query("SELECT 1").execute(&mut *sql_tx).await;
    sql_tx.commit().await.unwrap();
}
