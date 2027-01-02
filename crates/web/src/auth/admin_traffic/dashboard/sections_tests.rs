use super::*;

fn sample() -> Report {
    serde_json::from_value(serde_json::json!({
        "version": 1, "from": 900, "to": 1800, "matched": true, "partial": false,
        "requests": 5, "edge_requests": 5, "monitoring": 1, "local": 0,
        "external": 4, "edge_external": 4, "blocked": 1, "upstream": 4,
        "forwarded_denials": 0, "signals": 0, "dry_run": 0, "sources": 2,
        "peak_rpm": 3, "p95_ms": 25, "statuses": {"200": 4, "403": 1},
        "classes": {"rows": [{"key":"monitoring","requests":1},
                             {"key":"allowed_other","requests":3},
                             {"key":"unmatched","requests":1}], "omitted_requests":0},
        "activity": {"rows":[{"key":"UNKNOWN","requests":4}],"omitted_requests":0},
        "networks": {"rows":[{"key":"UNKNOWN","requests":4}],"omitted_requests":0},
        "countries": {"rows":[{"key":"UNKNOWN","requests":4}],"omitted_requests":0},
        "asns": {"rows":[{"key":"UNKNOWN","requests":4}],"omitted_requests":0},
        "invalid_security":0, "invalid_edge":0, "empty_security":0, "empty_edge":0,
        "geo":"unavailable", "geo_epoch":null, "complete_sources":2,
        "incomplete_sources":0, "max_source_rpm":3, "burst_sources":0,
        "probe_windows":0
    }))
    .unwrap()
}

#[test]
fn each_rolling_tab_uses_the_same_validated_report() {
    let report = sample();
    let overview = render_view(&report, 900, 1800, 1800, View::Overview).unwrap();
    assert!(overview.contains("Обзор VPS"));
    assert!(!overview.contains("Классификация EDGE"));
    assert!(!overview.contains("<h2>Страны</h2>"));
    let traffic = render_view(&report, 900, 1800, 1800, View::Traffic).unwrap();
    assert!(traffic.contains("HTTP-статусы SECURITY"));
    let bots = render_view(&report, 900, 1800, 1800, View::Bots).unwrap();
    assert!(bots.contains("Классификация EDGE"));
    assert!(!bots.contains("<h2>Страны</h2>"));
    let geo = render_view(&report, 900, 1800, 1800, View::Geography).unwrap();
    assert!(geo.contains("<h2>Страны</h2>"));
    assert!(!geo.contains("Классификация EDGE"));
    let diagnostics = render_view(&report, 900, 1800, 1800, View::Diagnostics).unwrap();
    assert!(diagnostics.contains("Сверка наблюдаемых агрегатов"));
    let legacy = render(&report, 900, 1800, 1800).unwrap();
    assert!(legacy.contains("Классификация EDGE"));
    assert!(legacy.contains("<h2>Страны</h2>"));
}

#[test]
fn invalid_hidden_group_rejects_all_views() {
    let mut report = sample();
    report.countries.rows[0].key = "<script>".to_owned();
    for view in [
        View::Overview,
        View::Traffic,
        View::Bots,
        View::Geography,
        View::Diagnostics,
        View::LegacyVps,
    ] {
        assert!(render_view(&report, 900, 1800, 1800, view).is_none());
    }
}
