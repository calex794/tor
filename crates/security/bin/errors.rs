//! Offline, bounded UTC-day counters. Input lines and arbitrary strings
//! never leave this process. No writes to the original security reports.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

mod storage;
pub(super) use storage::run;

const DAY: u64 = 86400;
const MAX_ROWS: usize = 5000;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Event {
    schema: String,
    ts: f64,
    status: u16,
    method: String,
    origin: String,
    surface: String,
    route: String,
    class: String,
    path: String,
    source: String,
    from: String,
}

fn public(path: &str) -> bool {
    if matches!(
        path,
        "/" | "/catalog"
            | "/robots.txt"
            | "/sitemap.xml"
            | "/favicon.ico"
            | "/assets/site.css"
            | "/assets/site-ui.css"
    ) {
        return true;
    }
    path.strip_prefix("/books/")
        .or_else(|| path.strip_prefix("/reader/"))
        .is_some_and(|id| {
            (1..=9).contains(&id.len())
                && !id.starts_with('0')
                && id.bytes().all(|b| b.is_ascii_digit())
        })
}

#[derive(Default, Deserialize, Serialize)]
struct Row {
    first: u64,
    last: u64,
    hits: u64,
    sources: [u64; 4],
    refs: BTreeMap<String, u64>,
}

#[derive(Default, Deserialize, Serialize)]
struct Day {
    eligible: u64,
    omitted: u64,
    scanner: u64,
    invalid: u64,
    overflow: u64,
    rows: BTreeMap<String, Row>,
}

#[derive(Default, Deserialize, Serialize)]
struct Report {
    version: u8,
    start: u64,
    updated: u64,
    partial: bool,
    days: BTreeMap<u64, Day>,
    #[serde(skip)]
    size: usize,
}

impl Report {
    fn prepare(&mut self, now: u64) {
        self.days
            .retain(|d, _| *d <= now / DAY && *d + 30 > now / DAY);
        self.size = self.days.values().map(|d| d.rows.len()).sum();
        self.version = 1;
        if self.start == 0 {
            self.start = now;
        }
        self.updated = now;
    }

    fn ingest(&mut self, bytes: &[u8]) {
        let today = self.updated / DAY;
        let Ok(e) = serde_json::from_slice::<Event>(bytes) else {
            self.days.entry(today).or_default().invalid += 1;
            return;
        };
        let ts = e.ts as u64;
        let source = ["internal", "external", "none", "invalid"]
            .iter()
            .position(|v| *v == e.source);
        if e.schema != "tor.error_track.v1"
            || e.status != 404
            || ts > self.updated + 1
            || ts == 0
            || source.is_none()
            || !matches!(e.origin.as_str(), "edge" | "upstream" | "unknown")
            || !matches!(e.surface.as_str(), "asset" | "api" | "page" | "other")
            || !matches!(
                e.method.as_str(),
                "GET" | "HEAD" | "POST" | "PUT" | "DELETE" | "PATCH" | "OPTIONS" | "other"
            )
            || !matches!(
                e.class.as_str(),
                "scanner_candidate"
                    | "unmatched"
                    | "allowed_other"
                    | "ai_crawler_claimed"
                    | "crawler_claimed"
                    | "monitoring"
                    | "local_peer"
            )
            || !matches!(
                e.route.as_str(),
                "reading"
                    | "discovery"
                    | "static"
                    | "other"
                    | "admin"
                    | "operator"
                    | "relay"
                    | "account"
                    | "auth"
            )
        {
            self.days.entry(today).or_default().invalid += 1;
            return;
        }
        if ts / DAY + 30 <= today {
            return;
        }
        self.start = self.start.min(ts);
        let day = self.days.entry(ts / DAY).or_default();
        if e.class == "scanner_candidate" {
            day.scanner += 1;
            return;
        }
        if !public(&e.path)
            || !matches!(e.method.as_str(), "GET" | "HEAD")
            || !matches!(
                e.route.as_str(),
                "reading" | "discovery" | "static" | "other"
            )
            || matches!(e.class.as_str(), "monitoring" | "local_peer")
        {
            day.omitted += 1;
            return;
        }
        day.eligible += 1;
        let key = format!("{}|{}|{}", e.path, e.surface, e.origin);
        if !day.rows.contains_key(&key) {
            if self.size >= MAX_ROWS {
                day.overflow += 1;
                return;
            }
            self.size += 1;
        }
        let row = day.rows.entry(key).or_default();
        row.first = if row.first == 0 {
            ts
        } else {
            ts.min(row.first)
        };
        row.last = row.last.max(ts);
        row.hits += 1;
        row.sources[source.unwrap_or(3)] += 1;
        if e.source == "internal"
            && public(&e.from)
            && (row.refs.len() < 5 || row.refs.contains_key(&e.from))
        {
            *row.refs.entry(e.from).or_default() += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_and_closed() {
        let mut r = Report::default();
        r.prepare(100 * DAY);
        let mut e = serde_json::json!({
            "schema":"tor.error_track.v1","ts":100*DAY,"status":404,"method":"GET",
            "origin":"upstream","surface":"page","class":"allowed_other","route":"reading",
            "path":"/books/7","source":"internal","from":"/reader/8"
        });
        r.ingest(e.to_string().as_bytes());
        e["from"] = "/login?token=private".into();
        r.ingest(e.to_string().as_bytes());
        for path in [
            "/books/01",
            "/reader/1234567890",
            "/books/1?private",
            "//host",
            "/me",
            "/books/%31",
        ] {
            e["path"] = path.into();
            r.ingest(e.to_string().as_bytes());
        }
        r.ingest(b"not-json");
        let d = &r.days[&100];
        assert_eq!((d.eligible, d.omitted, d.invalid), (2, 6, 1));
        assert_eq!(d.rows["/books/7|page|upstream"].refs.len(), 1);
        assert!(!serde_json::to_string(&r).unwrap().contains("private"));
        r.prepare(130 * DAY);
        assert!(r.days.is_empty());
    }
}
