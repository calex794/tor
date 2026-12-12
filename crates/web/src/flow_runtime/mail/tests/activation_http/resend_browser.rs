//! Both browser phases use the fixture's configured Origin and the real router.
use super::{Router, ORIGIN};
use std::{io::Write, net::SocketAddr, path::Path, process::Stdio};

pub(super) async fn run(app: &Router, phase: &'static str, session: &str, proof: &str) {
    assert_eq!(ORIGIN, "http://127.0.0.1:3098");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:3098")
        .await
        .expect("disposable mail browser port");
    let router = app.clone();
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .expect("disposable mail browser server");
    });
    let payload = zeroize::Zeroizing::new(serde_json::to_vec(&[phase, session, proof]).unwrap());
    let outcome = tokio::task::spawn_blocking(move || {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let script = root.join("../../tools/enot_resend_browser.cjs");
        let mut browser = std::process::Command::new("timeout")
            .args(["-k", "5s", "60s", "node"])
            .arg(script)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("start resend browser");
        let written = browser.stdin.take().unwrap().write_all(&payload);
        let status = browser.wait().expect("wait for resend browser");
        written.expect("pipe disposable mail inputs");
        status
    })
    .await;
    server.abort();
    let _ = server.await;
    assert!(outcome.unwrap().success(), "resend browser failed: {phase}");
}
