use serde_json::Value;
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};
const STAMP: &str = "2026-12-21T12:00:00Z";
const EVENT: &str =
    "ts=2026-12-21T11:55:00Z ip=192.0.2.9 method=GET status=404 route=trap limiter=- rt=0.212\n";
const EDGE: &str = r#"{"ts":"2026-12-21T11:55:00Z","class":"allowed_other","route":"reading","method":"GET","allowed":"1","status":"404","limit":"-","rt":"0.003","urt":"-","upstream_status":"-","bytes":"0"}"#;

fn run(args: &[&str], path: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_tor-security"))
        .args(args)
        .arg("--file")
        .arg(path)
        .output()
        .unwrap()
}
fn data(output: Output, code: i32) -> Value {
    assert_eq!(output.status.code(), Some(code), "{:?}", output.stderr);
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn public_window_is_address_free_including_invalid_records() {
    let dir = std::env::temp_dir().join(format!("tor-report-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let path = dir.join("events");
    let previous = dir.join("previous");
    let events = EVENT.repeat(10)
        + &EVENT
            .replace("192.0.2.9", "2001:db8::17")
            .replace("trap", "reading")
        + "ip=192.0.2.99 session=private-marker\n";
    fs::write(&path, events).unwrap();
    for flags in [
        ["--minutes", "15"],
        ["--hours", "1"],
        ["--hours", "24"],
        ["--days", "7"],
    ] {
        let r = data(
            run(
                &[
                    "report", "--at", STAMP, "--json", "--db", "missing", flags[0], flags[1],
                ],
                &path,
            ),
            1,
        );
        assert_eq!(r["requests"], 11);
        assert_eq!(r["request_time"]["p95_ms"], 212);
        assert_eq!(r["source_rate"]["max_observed_source_rpm"], 10);
        assert_eq!(r["source_rate"]["complete_sources"], 2);
        assert_eq!(r["source_rate"]["incomplete_sources"], 0);
        assert_eq!(r["by_country"]["UNKNOWN"]["requests"], 11);
        assert_eq!(r["by_country"]["UNKNOWN"]["request_percent"], 100.0);
        assert_eq!(r["by_network"]["UNKNOWN"]["request_percent"], 100.0);
        assert_eq!(r["by_activity"]["SCANNER"]["requests"], 10);
        assert_eq!(r["by_activity"]["UNKNOWN"]["requests"], 1);
        assert_eq!(r["scanner_source_request_percent"], 90.91);
        assert_eq!(r["invalid_lines"], 1);
        for bad in [
            "192.0.2",
            "2001:db8",
            "session",
            "private-marker",
            "/24",
            "/64",
        ] {
            assert!(!r.to_string().contains(bad));
        }
    }
    let r = data(run(&["lookup", "192.0.2.9", "--at", STAMP], &path), 1);
    assert_eq!(r["selected"]["observed"]["requests"], 10);
    assert_eq!(r["selected"]["observed"]["peak_rpm"], 10);
    assert_eq!(r["selected"]["behavior"], "SCANNER");
    assert!(r["selected"]["observed"]["unique_paths"].is_null());
    fs::hard_link(&path, &previous).unwrap();
    for args in [
        vec!["edge", "--show-full-ip"],
        vec!["report", "--days", "8"],
        vec!["report", "--show-full-ip"],
        vec!["report", "--hours", "4294967295"],
        vec!["legacy", "--minutes", "1441"],
        vec!["report", "--previous", previous.to_str().unwrap()],
    ] {
        let output = run(&args, &path);
        assert_eq!(output.status.code(), Some(2));
        assert!(output.stdout.is_empty());
    }
    let corrupt = dir.join("input.gz");
    fs::write(&corrupt, b"secret").unwrap();
    let out = run(&["report"], &corrupt);
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn distributed_probe_report_is_independent_of_ordinary_load() {
    let path = std::env::temp_dir().join(format!("tor-distributed-{}", std::process::id()));
    let mut events = String::new();
    for n in [1, 2, 3, 1, 2, 3, 1, 2] {
        events.push_str(&EVENT.replace("192.0.2.9", &format!("192.0.2.{n}")));
    }
    for n in 10..=30 {
        let normal = EVENT
            .replace("192.0.2.9", &format!("192.0.2.{n}"))
            .replace("route=trap", "route=reading");
        events.push_str(&normal);
    }
    events.push_str(&EVENT.replace("route=trap", "route=monitoring").repeat(10));
    fs::write(&path, events).unwrap();
    let r = data(
        run(&["report", "--at", STAMP, "--db", "missing"], &path),
        0,
    );
    let probes = &r["distributed_probes"];
    assert_eq!(r["requests"], 39);
    assert_eq!(r["monitoring_requests"], 10);
    assert_eq!(probes["signal_windows"], 1);
    assert_eq!(probes["top_windows"][0]["trap_hits"], 8);
    assert_eq!(probes["top_windows"][0]["observed_sources"], 3);
    assert_eq!(probes["top_windows"][0]["unknown_asn_sources"], 3);
    assert!(!r.to_string().contains("192.0.2."));
    fs::remove_file(path).unwrap();
}

#[test]
fn separate_local_static_denied_forwarded_and_dry_run() {
    let path = std::env::temp_dir().join(format!("tor-edge-{}", std::process::id()));
    let blocked = EDGE
        .replace("allowed_other", "scanner_candidate")
        .replace(r#""allowed":"1""#, r#""allowed":"0""#);
    let reached = |s: &str| s.replace(r#""urt":"-""#, r#""urt":"0.001""#);
    let limit = |s: &str| EDGE.replace(r#""limit":"-""#, &format!(r#""limit":"{s}""#));
    let events = [
        EDGE.replace("reading", "static"),
        blocked.clone(),
        reached(&blocked),
        limit("REJECTED"),
        reached(&limit("REJECTED_DRY_RUN")),
        reached(
            &EDGE
                .replace("404", "200")
                .replace("allowed_other", "crawler_claimed"),
        ),
    ];
    fs::write(&path, events.join("\n") + "\n").unwrap();
    let r = data(
        run(&["edge", "--hours", "24", "--at", STAMP, "--json"], &path),
        1,
    );
    let e = &r["effectiveness"];
    assert_eq!(r["forwarded_denials"], 1);
    assert_eq!(e["perimeter_denied_without_upstream"], 2);
    assert_eq!(e["other_without_upstream"], 1);
    assert_eq!(e["with_upstream_evidence"], 3);
    assert_eq!(e["upstream_claimed_crawlers"], 1);
    assert_eq!(e["upstream_signals"], 2);
    assert_eq!(e["upstream_would_reject"], 1);
    assert_eq!(e["upstream_scanner_candidates"], 1);
    assert_eq!(e["perimeter_denied_percent"], 33.33);
    assert!(r.get("traffic").is_none());
    fs::write(&path, "").unwrap();
    let r = data(run(&["edge", "--json"], &path), 0);
    assert!(r["effectiveness"]["perimeter_denied_percent"].is_null());
    fs::remove_file(path).unwrap();
}

#[test]
fn historical_summary_never_merges_sections_or_extrapolates_top_sources() {
    let path = std::env::temp_dir().join(format!("tor-history-{}", std::process::id()));
    let row="192.0.2.1 total= 100 unique_paths= 55 peak_rps= 12 peak_rpm= 55 status= {'404': 95, '200': 5} flags= {'UNCLASSIFIED': 100}\n";
    let header = "GENERAL\nTOTAL: 500\nUNIQUE IP: 77\n=== IP BEHAVIOR ===\n";
    let rows=header.to_owned()+row+"=== IDENTICAL SCAN GROUPS ===\nTOR HTTPS\nTOTAL: 100\nUNIQUE IP: 1\n=== IP BEHAVIOR ===\n"+row;
    fs::write(&path, rows).unwrap();
    let r = data(run(&["history", "--section", "general"], &path), 0);
    assert_eq!(r["unprofiled_requests"], 400);
    assert_eq!(r["traffic"]["scanner_source_request_percent"], 20.0);
    assert!(!r.to_string().contains("192.0.2"));
    let r = data(
        run(
            &["history", "--section", "https", "--ip", "192.0.2.1"],
            &path,
        ),
        0,
    );
    assert_eq!(r["observed"]["unique_paths"], 55);
    assert_eq!(r["http_404_percent"], 95.0);
    fs::write(&path, header.to_owned() + "UNPARSED: 2\n" + row).unwrap();
    let warning = data(run(&["history", "--section", "general"], &path), 1);
    assert_eq!(warning["unparsed"], 2);
    assert_eq!(
        warning["traffic"]["by_activity"]["UNKNOWN"]["requests"],
        400
    );
    for bad in [
        header.to_owned() + &row.replace("404", "abc"),
        header.to_owned() + row + row,
        header.to_owned() + &row.replace("95", "97"),
    ] {
        fs::write(&path, bad).unwrap();
        assert_eq!(
            run(&["history", "--section", "general"], &path)
                .status
                .code(),
            Some(2)
        );
    }
    fs::remove_file(path).unwrap();
}
