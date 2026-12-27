use serde_json::Value;
use std::{fs, process::Command};

#[test]
fn cli_reports_have_explicit_windows_and_no_raw_ip() {
    let dir = std::env::temp_dir().join(format!("tor-security-report-cli-{}", std::process::id()));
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

#[test]
fn cli_auto_rotation_reads_plain_and_gzip_without_changing_explicit_replay() {
    use flate2::{write::GzEncoder, Compression};
    use std::io::Write;

    let dir = std::env::temp_dir().join(format!("tor-security-rotate-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let file = dir.join("security.log");
    let row = |day: &str| {
        format!(
        "ts=2026-12-{day}T11:59:30Z ip=192.0.2.1 method=GET status=200 route=reading limiter=- rt=0.07\n"
    )
    };
    fs::write(&file, row("20")).unwrap();
    fs::write(dir.join("security.log.1"), row("19")).unwrap();
    let mut gz = GzEncoder::new(
        fs::File::create(dir.join("security.log.2.gz")).unwrap(),
        Compression::default(),
    );
    gz.write_all(row("18").as_bytes()).unwrap();
    gz.finish().unwrap();
    let run = |extra: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_tor-security"))
            .args(["report", "--days", "3", "--at", "2026-12-20T12:00:00Z"])
            .arg("--file")
            .arg(&file)
            .arg("--db")
            .arg(dir.join("missing.mmdb"))
            .args(extra)
            .output()
            .unwrap()
    };
    let manual = run(&[]);
    assert!(manual.status.success());
    let json: Value = serde_json::from_slice(&manual.stdout).unwrap();
    assert_eq!(json["requests"], 1);
    let automatic = run(&["--auto-rotate"]);
    assert!(automatic.status.success());
    let json: Value = serde_json::from_slice(&automatic.stdout).unwrap();
    assert_eq!(json["requests"], 3);
    assert_eq!(json["coverage"]["input_files"], 3);
    let conflict = run(&["--auto-rotate", "--previous", "unused"]);
    assert_eq!(conflict.status.code(), Some(2));
    fs::write(dir.join("security.log.2"), row("18")).unwrap();
    assert_eq!(run(&["--auto-rotate"]).status.code(), Some(2));
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn paired_text_report_uses_one_window_and_never_adds_overlapping_logs() {
    let dir = std::env::temp_dir().join(format!("tor-security-pair-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let security = dir.join("security.log");
    let edge = dir.join("edge.log");
    let row = "ts=2026-12-20T11:59:30Z ip=192.0.2.1 method=GET status=200 route=local_peer limiter=- rt=0.07\n";
    fs::write(&security, row).unwrap();
    let event = r#"{"ts":"2026-12-20T11:59:30Z","class":"local_peer","route":"reading","method":"GET","allowed":"1","status":"200","limit":"-","rt":"0.070","urt":"0.069","upstream_status":"200","bytes":"0"}"#;
    fs::write(&edge, format!("{event}\n")).unwrap();
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_tor-security"))
            .args(["report", "--hours", "24", "--at", "2026-12-20T12:00:00Z"])
            .arg("--file")
            .arg(&security)
            .arg("--edge-file")
            .arg(&edge)
            .arg("--db")
            .arg(dir.join("missing.mmdb"))
            .arg("--text")
            .output()
            .unwrap()
    };
    let result = run();
    assert!(result.status.success());
    let text = String::from_utf8(result.stdout).unwrap();
    assert!(text.contains("Мониторинг: 0; локальные диагностики: 1; прочие: 0."));
    assert!(text.contains("наблюдаемые агрегаты совпадают"));
    assert!(text.contains("пик 1 запр./мин.; P95 70 мс"));
    assert!(!text.contains("192.0.2.1"));
    fs::write(&edge, format!("{event}\n{event}\n")).unwrap();
    let result = run();
    assert_eq!(result.status.code(), Some(1));
    assert!(String::from_utf8(result.stdout)
        .unwrap()
        .contains("РАСХОЖДЕНИЕ"));
    fs::remove_dir_all(dir).unwrap();
}
