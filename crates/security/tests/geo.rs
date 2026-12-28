use std::fs;
use tor_security::domain::Geo;

// One node and one shared record, no real addresses or third-party data.
fn mmdb(kind: &str, organization: bool) -> Vec<u8> {
    fn string(out: &mut Vec<u8>, value: &str) {
        assert!(value.len() < 29);
        out.push(0x40 + value.len() as u8);
        out.extend_from_slice(value.as_bytes());
    }
    let mut out = vec![0, 0, 17, 0, 0, 17];
    out.resize(22, 0);
    out.push(if organization { 0xe6 } else { 0xe5 });
    for field in [
        "country_code",
        "ZZ",
        "country",
        "Demo",
        "continent_code",
        "EU",
        "continent",
        "Europe",
        "asn",
        "AS64512",
    ] {
        string(&mut out, field);
    }
    if organization {
        string(&mut out, "as_name");
        string(&mut out, "Fixture");
    }
    out.extend_from_slice(b"\xab\xcd\xefMaxMind.com");
    out.push(0xe8);
    string(&mut out, "binary_format_major_version");
    out.extend([0xa1, 2]);
    string(&mut out, "binary_format_minor_version");
    out.push(0xa0);
    string(&mut out, "ip_version");
    out.extend([0xa1, 6]);
    string(&mut out, "record_size");
    out.extend([0xa1, 24]);
    string(&mut out, "node_count");
    out.extend([0xc1, 1]);
    string(&mut out, "database_type");
    string(&mut out, kind);
    string(&mut out, "description");
    out.push(0xe1);
    string(&mut out, "en");
    string(&mut out, "Synthetic");
    string(&mut out, "build_epoch");
    out.extend([0x01, 0x02, 42]);
    out
}

#[test]
fn local_v4_v6_version_integrity_and_schema() {
    let path = std::env::temp_dir().join(format!("tor-security-geo-{}", std::process::id()));
    let file = fs::File::create_new(&path).unwrap();
    drop(file);
    let valid = mmdb("ipinfo test lite", true);
    fs::write(&path, &valid).unwrap();
    let geo = Geo::open(&path).unwrap();
    geo.verify().unwrap();
    assert_eq!(geo.version(), 42);
    for address in ["192.0.2.1", "2001:db8::1"] {
        let loc = geo.lookup(address.parse().unwrap()).unwrap().unwrap();
        assert_eq!(loc.asn, Some(64512));
        assert_eq!(loc.country_code.as_deref(), Some("ZZ"));
        assert_eq!(loc.organization.as_deref(), Some("Fixture"));
    }
    // The full aggregate uses the same local lookup for IPv4 and IPv6.
    use tor_security::{
        domain::{Network, Networks},
        services::{intelligence::Intelligence, logs::timestamp, window::Window},
    };
    let networks = Networks::parse(r#"{"64512":"HOSTING"}"#).unwrap();
    let window = Window::new(timestamp("2026-12-20T12:00:00Z").unwrap(), 1440, 1).unwrap();
    let mut report = Intelligence::new(window, Some(&geo), &networks);
    for address in ["192.0.2.1", "2001:db8::1"] {
        report.ingest(&format!(
            "ts=2026-12-20T11:59:30Z ip={address} method=GET status=200 route=reading limiter=- rt=0.07\n"
        ));
    }
    let report = report.finish();
    assert_eq!(report.db_epoch, Some(42));
    assert_eq!(report.breakdown.by_country["ZZ"].requests, 2);
    assert_eq!(
        report.breakdown.by_continent["EU"].request_percent,
        Some(100.0)
    );
    assert_eq!(report.breakdown.by_network[&Network::Hosting].requests, 2);
    let asn = &report.breakdown.by_asn["AS64512"];
    assert_eq!(asn.organization.as_deref(), Some("Fixture"));
    assert_eq!(asn.totals.requests, 2);
    assert_eq!(asn.totals.request_percent, Some(100.0));
    assert_eq!(report.breakdown.top_asns, ["AS64512"]);
    assert_eq!(report.breakdown.scanner_source_request_percent, Some(0.0));
    assert_eq!(report.distinct_sources, Some(2));
    for bad in [
        mmdb("wrong", true),
        mmdb("ipinfo test lite", false),
        valid[..40].to_vec(),
    ] {
        fs::write(&path, bad).unwrap();
        assert!(Geo::open(&path).is_err());
    }
    fs::remove_file(path).unwrap();
}

#[test]
#[ignore = "requires an IPinfo Lite sample file outside the repository"]
fn vendor_sample_schema() {
    use tor_security::domain::Location;
    let path = std::env::var_os("TOR_IPINFO_SAMPLE").expect("set TOR_IPINFO_SAMPLE");
    let reader = maxminddb::Reader::open_readfile(&path).unwrap();
    reader.verify().unwrap();
    let mut matched = 0;
    for row in reader.networks(Default::default()).unwrap().take(1000) {
        let loc = row.unwrap().decode::<Location>().unwrap().unwrap();
        if loc.asn.is_some()
            && loc.organization.is_some()
            && loc.country_code.is_some()
            && loc.continent_code.is_some()
        {
            matched += 1;
        }
    }
    assert!(matched > 0);
    println!("IPinfo Lite sample: {matched} complete network records");
    assert!(
        Geo::open(std::path::Path::new(&path)).is_err(),
        "sample must not replace the active database"
    );
}

#[test]
fn fallback_is_explicit_and_never_used_for_candidate_verification() {
    let dir = std::env::temp_dir().join(format!("tor-security-backup-{}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let current = dir.join("ipinfo_lite.mmdb");
    fs::write(&current, b"broken").unwrap();
    fs::write(
        dir.join("ipinfo_lite.previous.mmdb"),
        mmdb("ipinfo test lite", true),
    )
    .unwrap();
    let bin = env!("CARGO_BIN_EXE_tor-security");
    let run = |args: &[&str]| {
        std::process::Command::new(bin)
            .args(args)
            .arg("--db")
            .arg(&current)
            .output()
            .unwrap()
    };
    let output = run(&["lookup", "192.0.2.1"]);
    assert!(output.status.success());
    let data: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(data["geo_state"], "previous");
    assert_eq!(data["db_epoch"], 42);
    assert_eq!(run(&["verify-db"]).status.code(), Some(2));
    fs::remove_dir_all(dir).unwrap();
}
