use tor_security::{
    domain::{Activity, Evidence, Geo, Network, Networks},
    services::{
        input::lines,
        logs::{edge, security, timestamp},
        report::{Edge, Security},
        window::Window,
    },
};

const EVENT:&str="ts=2026-12-20T16:59:30+05:00 ip=2001:db8::17 method=GET status=404 route=reading limiter=- rt=0.07\n";
const EDGE: &str = r#"{"ts":"2026-12-20T11:59:30Z","class":"scanner_candidate","route":"other","method":"GET","allowed":"0","status":"404","limit":"-","rt":"0.001","urt":"-","upstream_status":"-","bytes":"9999999999999999999"}"#;
fn window() -> Window {
    Window::new(timestamp("2026-12-20T12:00:00Z").unwrap(), 15, 1).unwrap()
}

#[test]
fn trust_is_independent_of_network_and_errors() {
    let networks = Networks::default();
    assert_eq!(networks.classify(Some(396982)), Network::Hosting);
    assert_eq!(networks.classify(Some(24955)), Network::Isp);
    assert_eq!(networks.classify(Some(8075)), Network::Mixed);
    assert_eq!(networks.classify(Some(50300)), Network::Mixed);
    assert_eq!(networks.classify(Some(16276)), Network::Hosting);
    assert_eq!(networks.classify(Some(13335)), Network::Mixed);
    assert_eq!(networks.classify(None), Network::Unknown);
    assert_eq!(networks.classify(Some(64512)), Network::Unknown);
    assert_eq!(networks.classify(Some(197170)), Network::Hosting);
    assert_eq!(networks.classify(Some(12876)), Network::Hosting);
    assert_eq!(networks.classify(Some(12271)), Network::Isp);
    assert_eq!(networks.classify(Some(132203)), Network::Mixed);
    assert_eq!(networks.classify(Some(209334)), Network::Organization);
    assert_eq!(networks.classify(Some(61280)), Network::Organization);
    assert!(Networks::parse(r#"{"10":"BANNED"}"#).is_err());
    let mut data = Evidence::default();
    for _ in 0..100 {
        data.observe(404, false);
    }
    assert_eq!(data.classify(), Activity::ErrorHeavy);
    data.unique_paths = Some(80);
    data.peak_rpm = Some(80);
    assert_eq!(data.classify(), Activity::Scanner);
    let mut data = Evidence {
        requests: 100,
        verified_reader: true,
        ..Evidence::default()
    };
    assert_eq!(data.classify(), Activity::Reader);
    data.verified_crawler = true;
    assert_eq!(data.classify(), Activity::Unknown);
    data.verified_reader = false;
    assert_eq!(data.classify(), Activity::Crawler);
    data.verified_crawler = false;
    data.automation_hints = 90;
    assert_eq!(data.classify(), Activity::Automation);
    data.requests = u64::MAX;
    data.observe(404, true);
    assert_eq!(data.requests, u64::MAX);
}
#[test]
fn sparse_and_corroborated_probes_are_separate_from_plain_errors() {
    let source = |requests, http_404, probes| Evidence {
        requests,
        http_404,
        probes,
        ..Evidence::default()
    };
    assert_eq!(source(1, 1, 1).classify(), Activity::ScannerCandidate);
    assert_eq!(source(1000, 1, 1).classify(), Activity::ScannerCandidate);
    assert_eq!(source(10, 8, 3).classify(), Activity::Scanner);
    assert_eq!(source(10, 7, 3).classify(), Activity::Scanner);
    assert_eq!(source(3, 3, 3).classify(), Activity::Scanner);
    assert_eq!(source(2, 2, 2).classify(), Activity::ScannerCandidate);
    assert_eq!(source(20, 15, 3).classify(), Activity::ScannerCandidate);
    assert_eq!(source(20, 16, 3).classify(), Activity::Scanner);
    assert_eq!(source(19, 19, 0).classify(), Activity::Unknown);
    assert_eq!(source(20, 16, 0).classify(), Activity::ErrorHeavy);
    assert_eq!(source(20, 15, 0).classify(), Activity::Unknown);
    assert_eq!(source(329, 3, 0).classify(), Activity::Unknown);
    assert_eq!(
        source(u64::MAX, u64::MAX, 0).classify(),
        Activity::ErrorHeavy
    );
}

#[test]
fn burst_is_not_identity_or_proof_of_scanning() {
    let mut evidence = Evidence {
        requests: 120,
        peak_rpm: Some(119),
        ..Default::default()
    };
    assert_eq!(evidence.classify(), Activity::Unknown);
    evidence.peak_rpm = Some(120);
    assert_eq!(evidence.classify(), Activity::Burst);
    evidence.verified_reader = true;
    assert_eq!(evidence.classify(), Activity::Reader);
    assert!(evidence.is_burst());
    evidence.verified_reader = false;
    evidence.probes = 1;
    assert_eq!(evidence.classify(), Activity::ScannerCandidate);
    evidence.peak_rpm = None;
    assert!(!evidence.is_burst());
}

#[test]
fn oversized_torn_and_invalid_utf8_records_are_single_failures() {
    let input = [
        vec![b'x'; 200_000],
        b"tail\n".to_vec(),
        vec![255, b'\n'],
        EVENT.as_bytes().to_vec(),
        b"torn".to_vec(),
    ]
    .concat();
    let mut stats = Security::new(window(), false);
    lines(&input[..], |s| stats.ingest(s)).unwrap();
    let out = serde_json::to_value(stats.finish()).unwrap();
    assert_eq!(out["invalid_lines"], 3);
    assert_eq!(out["requests"], 1);
    assert_eq!(out["candidate_sources"][0]["source"], "2001:db8::/64");
    assert_eq!(
        out["coverage"]["empty_full_minutes_utc"]
            .as_array()
            .unwrap()
            .len(),
        14
    );
    assert!(!out.to_string().contains("::17"));
}
#[test]
fn no_untrusted_dimensions_or_ambiguous_values() {
    for s in [
        EVENT.replace("GET", "secret"),
        EVENT.replace("rt=0.07", "rt=NaN"),
        EVENT.replace("reading", "/secret"),
        EVENT.replace("ip=", "ip=127.0.0.1 ip="),
        EVENT.replace("::17", "::17%eth0"),
        EVENT.replace("+05:00", ""),
    ] {
        assert!(security(&s).is_none());
    }
    for s in [
        EDGE.replacen('{', r#"{"ts":"bad","#, 1),
        EDGE.replace("0.001", "1e-2"),
        EDGE.replace("scanner_candidate", "crawler_claimed"),
        EDGE.replace("0.001", "1.0001"),
        EDGE.replace("404", "604"),
        EDGE.replace("GET", "SECRET"),
        EDGE.replace("other", "trap"),
        EDGE.replacen('{', r#"{"ip":"198.51.100.40","#, 1),
    ] {
        assert!(edge(&s).is_none());
    }
    assert!(Geo::open(std::path::Path::new("Cargo.toml")).is_err());
}
#[test]
fn upstream_time_alone_counts_and_large_byte_sums_are_exact() {
    let mut handler = Edge::new(window());
    handler.ingest(EDGE);
    handler.ingest(&EDGE.replace(r#""urt":"-""#, r#""urt":"0.000""#));
    let out = handler.finish();
    assert_eq!(out.forwarded_denials, 1);
    assert_eq!(out.classes["scanner_candidate"].upstream, 1);
    assert!(serde_json::to_string(&out)
        .unwrap()
        .contains("19999999999999999998"));
}
#[test]
fn wrong_and_boundary_times() {
    let now = timestamp("2026-12-20T12:00:00Z").unwrap();
    assert!(Window::new(now, 10081, 1).is_none());
    assert!(Window::new(now, 0, 1).is_none());
    let mut handler = Edge::new(window());
    for ts in ["11:44:59", "11:45:00", "12:00:00", "12:00:01"] {
        handler.ingest(&EDGE.replace("11:59:30", ts));
    }
    let report = handler.finish();
    assert_eq!(
        (report.summary.requests, report.summary.outside_window),
        (2, 2)
    );
}

#[test]
fn historical_windows_share_no_midnight_record() {
    let boundary = timestamp("2026-12-21T00:00:00Z").unwrap();
    let next = timestamp("2026-12-22T00:00:00Z").unwrap();
    let event = "ts=2026-12-21T00:00:00Z ip=192.0.2.1 method=GET status=200 route=reading limiter=- rt=0.07";
    let mut before = Security::new(
        Window::new(boundary, 1440, 1)
            .unwrap()
            .with_exclusive_end(),
        false,
    );
    let mut after = Security::new(
        Window::new(next, 1440, 1).unwrap().with_exclusive_end(),
        false,
    );
    before.ingest(event);
    after.ingest(event);
    assert_eq!(before.finish().summary.requests, 0);
    assert_eq!(after.finish().summary.requests, 1);
    let mut rolling = Security::new(Window::new(boundary, 1440, 1).unwrap(), false);
    rolling.ingest(event);
    assert_eq!(rolling.finish().summary.requests, 1);
}
