//! Capture real, already authorized SSR routes in disposable CI only.
use axum::Router;
use std::process::Command;

pub(super) async fn capture(app: &Router, cookie: &str, targets: &[(&str, &str)]) -> bool {
    if std::env::var("GITHUB_ACTIONS").as_deref() != Ok("true")
        || std::env::var_os("TOR_ENOT_AUDIT_SHOTS").is_none()
    {
        return false;
    }
    assert_eq!(
        std::env::var("TEST_DATABASE_URL").as_deref(),
        Ok("postgresql://tor_app:tor-ci-app@127.0.0.1:5432/tor_ci")
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:3098")
        .await
        .expect("disposable visual fixture port");
    let router = app.clone();
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            router.into_make_service_with_connect_info::<std::net::SocketAddr>(),
        )
        .await
        .expect("disposable visual fixture server");
    });
    let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tools/enot_special_get_audit.cjs");
    let targets = serde_json::to_string(targets).expect("fixture routes");
    let cookie = cookie.to_owned();
    let output = tokio::task::spawn_blocking(move || {
        Command::new("timeout")
            .args(["-k", "5s", "90s", "node"])
            .arg(script)
            .env("ENOT_UI_SPECIAL_COOKIE", cookie)
            .env("ENOT_UI_SPECIAL_TARGETS", targets)
            .output()
    })
    .await
    .expect("visual fixture task");
    server.abort();
    let _ = server.await;
    assert!(
        output.expect("Chromium fixture process").status.success(),
        "visual fixture capture failed"
    );
    true
}
