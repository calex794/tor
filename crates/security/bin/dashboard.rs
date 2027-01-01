//! Fixed, aggregate-only export for the administrator dashboard.
mod history;
use serde_json::{json, Map, Value};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};
use time::{format_description::well_known::Rfc3339, OffsetDateTime, UtcOffset};

const PRIVATE: &str = "/var/lib/tor-security-reports";
const PUBLIC: &str = "/var/lib/tor-security-dashboard/public";
const LIMIT: u64 = 8 * 1024 * 1024;
const PERIODS: [(&str, u64); 4] = [
    ("15min", 15),
    ("hourly", 60),
    ("daily", 1440),
    ("weekly", 10080),
];
const CLASSES: &[&str] = &[
    "monitoring",
    "local_peer",
    "crawler_claimed",
    "ai_crawler_claimed",
    "scanner_candidate",
    "unmatched",
    "allowed_other",
];
const ACTIVITIES: &[&str] = &[
    "READER",
    "CRAWLER",
    "SCANNER",
    "SCANNER_CANDIDATE",
    "ERROR_HEAVY",
    "BURST",
    "AUTOMATION",
    "UNKNOWN",
];
const NETWORKS: &[&str] = &["ISP", "HOSTING", "MIXED", "ORGANIZATION", "UNKNOWN"];

fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

fn read(path: &Path) -> io::Result<Value> {
    if path.canonicalize()? != path || !path.symlink_metadata()?.is_file() {
        return Err(invalid());
    }
    let file = File::open(path)?;
    if file.metadata()?.len() > LIMIT {
        return Err(invalid());
    }
    let mut bytes = Vec::new();
    file.take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > LIMIT {
        return Err(invalid());
    }
    serde_json::from_slice(&bytes).map_err(|_| invalid())
}

fn n(v: &Value, key: &str) -> Option<u64> {
    v.get(key)?.as_u64()
}

fn nullable(v: &Value, key: &str) -> Option<Value> {
    match v.get(key)? {
        Value::Null => Some(Value::Null),
        value => value.as_u64().map(|x| json!(x)),
    }
}

fn utc(value: &Value) -> Option<u64> {
    let t = OffsetDateTime::parse(value.as_str()?, &Rfc3339).ok()?;
    if t.offset() != UtcOffset::UTC || t.nanosecond() != 0 {
        return None;
    }
    t.unix_timestamp().try_into().ok()
}

fn sum(values: impl IntoIterator<Item = u64>) -> Option<u64> {
    values.into_iter().try_fold(0u64, u64::checked_add)
}

fn statuses(v: &Value, requests: u64) -> Option<Map<String, Value>> {
    let raw = v.get("statuses")?.as_object()?;
    let mut result = Map::new();
    for (key, value) in raw {
        if key.len() != 3
            || !key.bytes().all(|b| b.is_ascii_digit())
            || !(100..=599).contains(&key.parse::<u16>().ok()?)
        {
            return None;
        }
        result.insert(key.clone(), json!(value.as_u64()?));
    }
    if sum(result.values().filter_map(Value::as_u64))? != requests {
        return None;
    }
    Some(result)
}

fn minutes(v: &Value, start: u64, end: u64, total: u64) -> Option<Vec<(u64, u64)>> {
    let rows = v.get("per_minute")?.as_array()?;
    if rows.len() > 10081 {
        return None;
    }
    let mut result = Vec::new();
    for row in rows {
        let t = utc(row.get("minute_utc")?)?;
        if t % 60 != 0
            || t < start / 60 * 60
            || t > end
            || result.last().is_some_and(|(previous, _)| *previous >= t)
        {
            return None;
        }
        result.push((t, n(row, "requests")?));
    }
    if sum(result.iter().map(|(_, count)| *count))? != total {
        return None;
    }
    Some(result)
}

fn groups(v: &Value, accept: impl Fn(&str) -> bool, total: u64, top: usize) -> Option<Value> {
    let raw = v.as_object()?;
    if raw.len() > 4098 {
        return None;
    }
    let mut rows = Vec::new();
    for (key, value) in raw {
        if !accept(key) {
            return None;
        }
        let count = n(value, "requests")?;
        rows.push((key, count));
    }
    if sum(rows.iter().map(|(_, count)| *count))? != total {
        return None;
    }
    rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    let omitted = sum(rows.iter().skip(top).map(|(_, count)| *count))?;
    rows.truncate(top);
    Some(json!({
        "rows": rows.iter().map(|(key,count)| json!({"key":key,"requests":count})).collect::<Vec<_>>(),
        "omitted_requests": omitted,
    }))
}

fn crawler_costs(classes: &Map<String, Value>) -> Option<Value> {
    let mut result = Map::new();
    for key in ["crawler_claimed", "ai_crawler_claimed"] {
        if let Some(row) = classes.get(key) {
            let count = n(row, "requests")?;
            let errors = n(row, "http_5xx")?;
            let upstream = n(row, "upstream")?;
            if errors > count || upstream > count {
                return None;
            }
            result.insert(key.into(), json!([n(row, "bytes")?, errors, upstream]));
        }
    }
    Some(Value::Object(result))
}

fn country(key: &str) -> bool {
    key == "UNKNOWN" || (key.len() == 2 && key.bytes().all(|b| b.is_ascii_uppercase()))
}

fn asn(key: &str) -> bool {
    matches!(key, "UNKNOWN" | "OTHER")
        || key.strip_prefix("AS").is_some_and(|number| {
            !number.is_empty()
                && number.bytes().all(|b| b.is_ascii_digit())
                && number.parse::<u32>().is_ok()
        })
}

fn coverage(v: &Value, length: u64, now: u64) -> Option<(u64, u64, bool, u64)> {
    if n(v, "minutes")? != length {
        return None;
    }
    let c = v.get("coverage")?;
    let start = utc(c.get("from_utc")?)?;
    let end = utc(c.get("to_utc")?)?;
    if end > now || end.checked_sub(start)? != length * 60 {
        return None;
    }
    let invalid = n(v, "invalid_lines")?;
    let partial = !c.get("observed_before_start")?.as_bool()?
        || c.get("input_truncated_by_report")?.as_bool()?
        || invalid > 0;
    let empty = c.get("empty_full_minutes_utc")?.as_array()?.len() as u64;
    if empty > length || !(1..=32).contains(&n(c, "input_files")?) {
        return None;
    }
    Some((start, end, partial, empty))
}

fn build(s: &Value, e: &Value, length: u64, now: u64) -> Option<Value> {
    if s.get("schema")?.as_str()? != "tor.security_intelligence.v1"
        || e.get("schema")?.as_str()? != "tor.edge_report.v2"
    {
        return None;
    }
    let (start, end, sp, empty) = coverage(s, length, now)?;
    let (es, ee, ep, edge_empty) = coverage(e, length, now)?;
    // Never combine different time windows; retain the previous valid export.
    if (start, end) != (es, ee) {
        return None;
    }
    let total = n(s, "requests")?;
    let edge_total = n(e, "requests")?;
    let ss = statuses(s, total)?;
    let es = statuses(e, edge_total)?;
    let sm = minutes(s, start, end, total)?;
    let em = minutes(e, start, end, edge_total)?;
    let monitoring = n(s, "monitoring_requests")?;
    let local = n(s, "local_peer_requests")?;
    let external = total.checked_sub(monitoring)?.checked_sub(local)?;
    if external != n(s, "profile_requests")?
        || total.checked_sub(monitoring)? != n(s, "non_monitoring_requests")?
    {
        return None;
    }
    let classes = e.get("classes")?.as_object()?;
    let class_count = |key: &str| {
        classes
            .get(key)
            .map_or(Some(0), |value| n(value, "requests"))
    };
    let edge_monitor = class_count("monitoring")?;
    let edge_local = class_count("local_peer")?;
    let matched = total == edge_total
        && ss == es
        && sm == em
        && monitoring == edge_monitor
        && local == edge_local;
    let effect = e.get("effectiveness")?;
    let blocked = n(effect, "perimeter_denied_without_upstream")?;
    let upstream = n(effect, "with_upstream_evidence")?;
    let other = n(effect, "other_without_upstream")?;
    if sum([blocked, upstream, other])? != edge_total {
        return None;
    }
    let denied = n(e, "forwarded_denials")?;
    let signals = n(effect, "upstream_signals")?;
    let dry_run = n(effect, "upstream_would_reject")?;
    if denied > upstream || signals > upstream || dry_run > signals {
        return None;
    }
    let rate = s.get("source_rate")?;
    let geo = s.get("geo_state")?.as_str()?;
    if !matches!(geo, "available" | "previous" | "unavailable") {
        return None;
    }
    let latency = match s.get("request_time")? {
        Value::Null => Value::Null,
        v => v
            .get("p95_ms")
            .map_or(Some(Value::Null), |_| nullable(v, "p95_ms"))?,
    };
    Some(json!({
        "version": 1, "from": start, "to": end,
        "matched": matched, "partial": sp || ep || !matched,
        "requests": total, "edge_requests": edge_total,
        "monitoring": monitoring, "local": local, "external": external,
        "edge_external": edge_total.checked_sub(edge_monitor)?.checked_sub(edge_local)?,
        "blocked": blocked, "upstream": upstream, "forwarded_denials": denied,
        "signals": signals, "dry_run": dry_run,
        "sources": nullable(s, "distinct_sources")?,
        "peak_rpm": sm.iter().map(|(_, count)| *count).max().unwrap_or(0),
        "p95_ms": latency,
        "statuses": ss,
        "crawler_costs": crawler_costs(classes)?,
        "classes": groups(&e["classes"], |key| CLASSES.contains(&key), edge_total, 7)?,
        "activity": groups(&s["by_activity"], |key| ACTIVITIES.contains(&key), external, 8)?,
        "networks": groups(&s["by_network"], |key| NETWORKS.contains(&key), external, 5)?,
        "countries": groups(&s["by_country"], country, external, 250)?,
        "asns": groups(&s["by_asn"], asn, external, 20)?,
        "invalid_security": n(s, "invalid_lines")?, "invalid_edge": n(e, "invalid_lines")?,
        "empty_security": empty, "empty_edge": edge_empty,
        "geo": geo, "geo_epoch": nullable(s, "db_epoch")?,
        "complete_sources": n(rate, "complete_sources")?,
        "incomplete_sources": n(rate, "incomplete_sources")?,
        "max_source_rpm": nullable(rate, "max_observed_source_rpm")?,
        "burst_sources": n(rate, "burst_sources")?,
        "probe_windows": n(s.get("distributed_probes")?, "signal_windows")?,
    }))
}

fn publish(dir: &Path, period: &str, value: &Value) -> io::Result<()> {
    let bytes = serde_json::to_vec(value).map_err(|_| invalid())?;
    let limit = if matches!(
        period,
        "history" | "history-hours" | "history-quarters" | "history-months"
    ) {
        2 * 1024 * 1024
    } else {
        256 * 1024
    };
    if bytes.len() > limit {
        return Err(invalid());
    }
    let temporary = dir.join(format!(".{period}.{}.tmp", std::process::id()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&temporary)?;
    let result = (|| {
        file.write_all(&bytes)?;
        file.set_permissions(fs::Permissions::from_mode(0o640))?;
        file.sync_all()?;
        fs::rename(&temporary, dir.join(format!("{period}.json")))?;
        File::open(dir)?.sync_all()
    })();
    let _ = fs::remove_file(temporary);
    result
}

pub(super) fn run() -> io::Result<()> {
    let private = Path::new(PRIVATE);
    let public = Path::new(PUBLIC);
    // Optional until the operator admits the isolated export directory.
    if public.canonicalize()? != public
        || !public.symlink_metadata()?.is_dir()
        || public.metadata()?.permissions().mode() & 0o7777 != 0o2750
    {
        return Err(invalid());
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| invalid())?
        .as_secs();
    let mut failed = false;
    for (period, length) in PERIODS {
        let result = (|| {
            let security = read(&private.join(format!("{period}-report.json")))?;
            let edge = read(&private.join(format!("{period}-edge.json")))?;
            let value = build(&security, &edge, length, now).ok_or_else(invalid)?;
            publish(public, period, &value)
        })();
        if result.is_err() {
            failed = true;
        }
    }
    if history::archive(public, now).is_err() {
        eprintln!("TOR_SECURITY_DASHBOARD_HISTORY_UNAVAILABLE");
        failed = true;
    }
    if failed {
        Err(invalid())
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actual_analyzers_produce_a_valid_private_free_export() {
        use tor_security::{
            domain::Networks,
            services::{intelligence::Intelligence, logs::timestamp, report::Edge, window::Window},
        };
        let end = timestamp("2026-12-20T12:00:00Z").unwrap();
        let networks = Networks::default();
        let mut security = Intelligence::new(Window::new(end, 15, 1).unwrap(), None, &networks);
        security.ingest("ts=2026-12-20T11:59:30Z ip=192.0.2.1 method=GET status=404 route=trap limiter=- rt=0.07");
        let mut edge = Edge::new(Window::new(end, 15, 1).unwrap()).with_effect();
        edge.ingest(r#"{"ts":"2026-12-20T11:59:30Z","class":"scanner_candidate","route":"other","method":"GET","allowed":"0","status":"404","limit":"-","rt":"0.001","urt":"-","upstream_status":"-","bytes":"0"}"#);
        let security = serde_json::to_value(security.finish()).unwrap();
        let edge = serde_json::to_value(edge.finish()).unwrap();
        let now = end.unix_timestamp().try_into().unwrap();
        let export = build(&security, &edge, 15, now).unwrap();
        assert_eq!(export["requests"], 1);
        assert_eq!(export["external"], 1);
        assert_eq!(export["blocked"], 1);
        assert_eq!(export["matched"], true);
        assert_eq!(export["partial"], true);
        assert_eq!(export["sources"], 1);
        assert!(!export.to_string().contains("192.0.2.1"));
    }

    #[test]
    fn crawler_budget_is_aggregate_and_bounded() {
        let mut v = json!({"crawler_claimed":{
            "requests":3,"bytes":400,"upstream":2,"http_5xx":1,"private":"secret"
        }});
        let costs = crawler_costs(v.as_object().unwrap()).unwrap();
        assert_eq!(costs, json!({"crawler_claimed":[400,1,2]}));
        v["crawler_claimed"]["http_5xx"] = json!(4);
        assert!(crawler_costs(v.as_object().unwrap()).is_none());
    }

    #[test]
    fn only_fixed_safe_group_keys_are_exported() {
        let v = json!({"RU":{"requests":4,"organization":"secret"}, "US":{"requests":1}});
        let out = groups(&v, country, 5, 1).unwrap();
        assert_eq!(
            out,
            json!({"rows":[{"key":"RU","requests":4}],"omitted_requests":1})
        );
        assert!(groups(&json!({"192.0.2.1":{"requests":1}}), country, 1, 10).is_none());
        assert!(groups(&v, country, 6, 10).is_none());
        assert!(asn("AS123"));
        assert!(!asn("AS<script>"));
    }

    #[test]
    fn rejects_bad_status_counts_and_minute_boundaries() {
        assert!(statuses(&json!({"statuses":{"200":2}}), 1).is_none());
        assert!(statuses(&json!({"statuses":{"xss":1}}), 1).is_none());
        let v = json!({"per_minute":[{"minute_utc":"2026-01-01T00:00:00+00:00","requests":1}]});
        let t = 1767225600;
        assert_eq!(minutes(&v, t, t + 60, 1), Some(vec![(t, 1)]));
        assert!(minutes(&v, t + 60, t + 120, 1).is_none());
    }
}
