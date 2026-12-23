use serde_json::Value;
use std::{fs, process::Command};

#[test]
fn cli_reports_have_explicit_windows_and_no_raw_ip() {
    let dir = std::env::temp_dir().join(format!(
        "tor-security-report-cli-{}",
        std::process::id()
    ));
    fs::create_dir(&dir).unwrap();
    let file = dir.join("security.log");
    let missing = dir.join("missing.mmdb");
    fs::write(
        &file,
        "ts=2026-12-20T11:59:30Z ip=192.0.2.1 method=GET status=200 route=reading limiter=- rt=0.07\n",
    )
    .unwrap();
    let bin = env!("CARGO_BIN_EXE_tor-security");
    let result = Command::new(bin)
        .args(["report", "--days", "7", "--at", "2026-12-20T12:00:00Z"])
        .arg("--file")
        .arg(&file)
        .arg("--db")
        .arg(&missing)
        .arg("--json")
        .output()
        .unwrap();
    assert!(result.status.success());
    let json: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(json["minutes"], 10080);
    assert_eq!(json["requests"], 1);
    assert_eq!(json["geo_state"], "unavailable");
    assert_eq!(json["by_activity"]["UNKNOWN"]["requests"], 1);
    assert_eq!(json["distinct_sources"], 1);
    assert!(!String::from_utf8_lossy(&result.stdout).contains("192.0.2.1"));
    for args in [
        vec!["report", "--days", "8"],
        vec!["report", "--hours", "4294967295"],
        vec!["report", "--hours", "1", "--days", "1"],
        vec!["legacy", "--minutes", "10080"],
        vec!["edge", "--show-full-ip"],
    ] {
        let result = Command::new(bin).args(args).output().unwrap();
        assert_eq!(result.status.code(), Some(2));
    }
    fs::remove_dir_all(dir).unwrap();
}
