//! Real browser acceptance for the explicitly assembled encrypted FREE reader.
//! Only the disposable PG/MinIO fixture and loopback are used.
use super::*;

pub(super) async fn verify(app: &Router, chapter: i64, version: i64, session: &str, saved: bool) {
    verify_inner(app, chapter, version, session, saved, false, false).await;
}

pub(super) async fn verify_flow(app: &Router, chapter: i64, version: i64, session: &str) {
    verify_inner(app, chapter, version, session, false, true, false).await;
}

pub(super) async fn verify_flow_restricted(app: &Router, chapter: i64, version: i64, session: &str) {
    verify_inner(app, chapter, version, session, false, true, true).await;
}

async fn verify_inner(
    app: &Router,
    chapter: i64,
    version: i64,
    session: &str,
    saved: bool,
    flow: bool,
    restricted: bool,
) {
    assert_eq!(ORIGIN, "http://127.0.0.1:3098");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:3098")
        .await
        .expect("DROP-U loopback browser listener");
    let http = app.clone();
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            http.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
        .expect("DROP-U real Axum reader");
    });
    let payload = json!({
        "chapter": chapter.to_string(),
        "version": version.to_string(),
        "session": session,
        "saved": saved,
        "flow": flow,
        "restricted": restricted,
        "text": TEXT_V2,
    });
    let script =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/drop_u_encrypted_free_browser.cjs");
    let result = tokio::task::spawn_blocking(move || {
        let mut child = Command::new("timeout")
            .args(["-k", "5s", "150s", "node"])
            .arg(script)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("DROP-U requires Node and Chromium");
        {
            let mut input = child.stdin.take().unwrap();
            serde_json::to_writer(&mut input, &payload).unwrap();
        }
        child.wait_with_output()
    })
    .await;
    server.abort();
    let _ = server.await;
    let output = result
        .expect("DROP-U browser runner")
        .expect("DROP-U browser process");
    assert!(
        output.status.success(),
        "DROP-U Chromium acceptance failed; saved={saved}, exit={:?}",
        output.status.code()
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let marker = if restricted {
        "FLOW_V3_RESTRICTED_LIVE_BROWSER_OK"
    } else if saved {
        "DROP_U_CHROMIUM_SAVED_AFTER_PAID_OK"
    } else {
        "DROP_U_CHROMIUM_CURRENT_GUEST_AND_CONFIRMED_PIN_OK"
    };
    assert!(stdout.lines().any(|line| line == marker));
    if flow && !restricted {
        assert!(stdout
            .lines()
            .any(|line| line == "FLOW_V3_ENCRYPTED_LIVE_BROWSER_OK"));
        println!("FLOW_V3_ENCRYPTED_LIVE_BROWSER_OK");
    }
    println!("{marker}");
}
