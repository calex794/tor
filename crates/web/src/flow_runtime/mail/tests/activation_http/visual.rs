//! Render authentic successful POST bodies without performing another POST.
use axum::Router;
use std::{io::Write, process::Stdio};

pub(super) async fn capture(app: &Router, review: String, confirm: String) {
    if std::env::var("GITHUB_ACTIONS").as_deref() != Ok("true")
        || !std::env::var_os("TOR_ENOT_AUDIT_SHOTS").is_some_and(|path| !path.is_empty())
    {
        return;
    }
    assert_eq!(
        std::env::var("TEST_DATABASE_URL").as_deref(),
        Ok("postgresql://tor_app:tor-ci-app@127.0.0.1:5432/tor_ci")
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("disposable visual asset port");
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let app = app.clone();
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
        .expect("disposable visual asset server");
    });
    let outcome = tokio::task::spawn_blocking(move || {
        let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tools/enot_mail_post_audit.cjs");
        let mut browser = std::process::Command::new("timeout")
            .args(["-k", "5s", "90s", "node"])
            .arg(script)
            .arg(origin)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("mail visual Chromium fixture");
        let payload = serde_json::to_vec(&[review, confirm]).expect("two mail visual responses");
        let written = browser.stdin.take().unwrap().write_all(&payload);
        let status = browser.wait().expect("wait for mail visual Chromium");
        written.expect("pipe mail visual responses");
        status
    })
    .await
    .expect("mail visual capture task");
    server.abort();
    let _ = server.await;
    assert!(outcome.success(), "mail visual capture failed");
}
