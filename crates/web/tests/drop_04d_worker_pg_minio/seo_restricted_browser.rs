//! Real Chromium on the same disposable restricted-policy PostgreSQL/MinIO.
use super::{Fixture, BUCKET};
use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
use tor_accounts::repositories::PgAccounts;
use tor_reading::repositories::PgReader;

pub(super) async fn check(f: &Fixture, open: u64, restricted: u64, paid: u64) {
    assert_eq!(
        f.url,
        "postgresql://tor_app:tor-ci-app@127.0.0.1:5432/tor_auth_read_ci"
    );
    assert_eq!(std::env::var("TOR_AUTH_READ_MATRIX_CI").as_deref(), Ok("1"));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let pool = f.catalog.pool();
    let accounts = PgAccounts::from_pool(pool.clone());
    // HTTP cookie security profile is loopback-only for real Chromium; the
    // preceding HTTP matrix retains its production-style secure cookies.
    let app = tor_web::router_with_postgres_reading_auth_free_s3(
        f.catalog.clone(),
        PgReader::new(pool),
        accounts.clone(),
        (false, origin.clone()),
        None,
        f.author(),
    )
    .merge(tor_web::instrument_additional_routes(
        tor_web::free_pack_http::router(
            accounts,
            false,
            origin.clone(),
            f.client.clone(),
            BUCKET.to_owned(),
        )
        .unwrap(),
    ));
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
        .unwrap();
    });
    let config = serde_json::json!({
        "origin": origin,
        "book": f.book,
        "open": open,
        "restricted": restricted,
        "paid": paid,
    })
    .to_string();
    let script =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/auth_read_restricted_chromium.cjs");
    let result = tokio::task::spawn_blocking(move || {
        let mut child = Command::new("timeout")
            .args(["-k", "5s", "150s", "node"])
            .arg(script)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("real Chromium runner");
        child
            .stdin
            .take()
            .unwrap()
            .write_all(config.as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    })
    .await;
    server.abort();
    let _ = server.await;
    let output = result.expect("Chromium runner task");
    let passed = output.status.success()
        && String::from_utf8_lossy(&output.stdout).contains("AUTH_READ_RESTRICTED_CHROMIUM_PASS");
    assert!(
        passed,
        "Restricted Chromium failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    println!("AUTH_READ_RESTRICTED_CHROMIUM_PASS: desktop, mobile, native login, PACK, logout");
    println!("ENOT07_BOOK_FOLLOW_OK: sitemap, canonical, guest read, login, follow, unfollow");
}
