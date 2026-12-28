//! H-09: discarded acknowledgement from the real optional queue route.
use super::*;

pub(super) async fn verify(
    catalog: &PgCatalog,
    authoring: &PgAuthoring,
    owner: i64,
    token: String,
    nonce: u128,
) {
    let book = new_book(
        &format!("tor-ci:s059-background:browser-retry:{nonce}"),
        "ru",
        &format!("Import replay fixture {nonce}"),
        &generate_session_token(),
    )
    .unwrap();
    let book = authoring.create_owned_book(owner, &book).await.unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let pool = catalog.pool();
    let accounts = PgAccounts::from_pool(pool.clone());
    let app = tor_web::router_with_postgres_reading_auth(
        catalog.clone(),
        tor_reading::repositories::PgReader::new(pool),
        accounts.clone(),
        false,
        origin.clone(),
    )
    .merge(tor_web::instrument_additional_routes(
        tor_web::chapter_import_queue_http::router(
            accounts,
            false,
            origin.clone(),
            Arc::new(FixtureStore::new("http")),
        ),
    ));
    let _server = Server(tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    }));
    let browser = tokio::task::spawn_blocking(move || {
        Command::new("node")
            .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
            .arg("tools/chapter_import_queue_retry_browser.cjs")
            .env("TOR_IMPORT_RETRY_ORIGIN", origin)
            .env("TOR_IMPORT_RETRY_BOOK", book.to_string())
            .env("TOR_IMPORT_RETRY_SESSION", token)
            .status()
            .unwrap()
    })
    .await
    .unwrap();
    assert!(
        browser.success(),
        "queued lost-response browser retry failed"
    );
    let filter = format!("FROM chapter_import_jobs WHERE book_id={book}");
    assert_eq!(sql(&format!("SELECT count(*) {filter}")), "1");
    assert_eq!(sql(&format!("SELECT status {filter}")), "queued");
    assert_eq!(count_chapters(book), "0");
    let parent = sql(&format!("SELECT encode(parent_trace_id,'hex') {filter}"));
    let parent = u128::from_str_radix(&parent, 16).unwrap();
    worker("complete", parent, 1).wait().await;
    assert_eq!(sql(&format!("SELECT count(*) {filter}")), "1");
    assert_eq!(sql(&format!("SELECT status {filter}")), "succeeded");
    assert_eq!(count_chapters(book), "2");
    println!("TOR_IMPORT_LOST_RESPONSE_REPLAY_OK mobile queue");
}
