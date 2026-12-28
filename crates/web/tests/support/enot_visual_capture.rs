//! Drive pinned Chromium against an already-running disposable fixture.
use std::process::Command;

pub(super) fn enabled() -> bool {
    if std::env::var("GITHUB_ACTIONS").as_deref() != Ok("true")
        || !std::env::var_os("TOR_ENOT_AUDIT_SHOTS").is_some_and(|path| !path.is_empty())
    {
        return false;
    }
    assert_eq!(
        std::env::var("TEST_DATABASE_URL").as_deref(),
        Ok("postgresql://tor_app:tor-ci-app@127.0.0.1:5432/tor_ci")
    );
    true
}

pub(super) async fn capture_existing(cookie: &str, targets: &[(&str, &str)]) -> bool {
    if !enabled() {
        return false;
    }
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
    assert!(
        output.expect("Chromium fixture process").status.success(),
        "visual fixture capture failed"
    );
    true
}
