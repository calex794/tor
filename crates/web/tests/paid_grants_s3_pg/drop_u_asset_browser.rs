//! Actual reader and image bytes from real disposable PG/MinIO.
use super::*;

pub(super) async fn verify(app: &Router, pinned: ChapterVersionRef, token: &str, mode: &str) {
    assert!(matches!(mode, "open" | "restricted" | "saved"));
    assert_eq!(ORIGIN, "http://127.0.0.1:3098");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:3098")
        .await
        .expect("disposable image reader listener");
    let app = app.clone();
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
        .expect("real image reader");
    });
    let fixture = json!({
        "chapter": pinned.chapter_id.wire(),
        "version": pinned.version_id.wire(),
        "asset": ASSET,
        "token": token,
        "mode": mode,
    });
    let script =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/drop_u_free_asset_browser.cjs");
    let output = tokio::task::spawn_blocking(move || {
        let mut child = Command::new("timeout")
            .args(["-k", "5s", "90s", "node"])
            .arg(script)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("disposable Chromium runner");
        {
            let mut input = child.stdin.take().unwrap();
            serde_json::to_writer(&mut input, &fixture).unwrap();
        }
        child.wait_with_output()
    })
    .await;
    server.abort();
    let _ = server.await;
    let output = output.unwrap().unwrap();
    assert!(
        output.status.success(),
        "real image reader failed: mode={mode}, exit={:?}",
        output.status.code()
    );
    let marker = match mode {
        "restricted" => "DROP_U_FREE_ASSET_CHROMIUM_RESTRICTED_OK",
        "saved" => "DROP_U_FREE_ASSET_CHROMIUM_SAVED_OK",
        _ => "DROP_U_FREE_ASSET_CHROMIUM_OPEN_OK",
    };
    assert!(String::from_utf8_lossy(&output.stdout)
        .lines()
        .any(|line| line == marker));
    println!("{marker}");
}
