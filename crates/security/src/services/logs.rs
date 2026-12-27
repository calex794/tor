use super::input::MAX_LINE;
use serde::Deserialize;
use std::net::IpAddr;
use time::{format_description::well_known::Rfc3339, OffsetDateTime, UtcOffset};

pub fn timestamp(s: &str) -> Option<OffsetDateTime> {
    let t = OffsetDateTime::parse(s, &Rfc3339)
        .ok()?
        .checked_to_offset(UtcOffset::UTC)?;
    if !(1..=9999).contains(&t.year()) || s.as_bytes().get(17..19) == Some(b"60") {
        return None;
    }
    t.replace_microsecond(t.microsecond()).ok()
}

fn method(s: &str) -> bool {
    matches!(
        s,
        "GET" | "HEAD" | "POST" | "PUT" | "PATCH" | "DELETE" | "OPTIONS" | "other"
    )
}
fn limit(s: &str) -> bool {
    matches!(
        s,
        "" | "-" | "PASSED" | "DELAYED" | "REJECTED" | "DELAYED_DRY_RUN" | "REJECTED_DRY_RUN"
    )
}
fn code(s: &str) -> Option<u16> {
    if s.len() != 3 || !s.bytes().all(|n| n.is_ascii_digit()) {
        return None;
    }
    s.parse().ok().filter(|n| (100..=599).contains(n))
}
fn ms(s: &str) -> Option<u64> {
    let (a, b) = match s.split_once('.') {
        Some((a, b)) if (1..=3).contains(&b.len()) => (a, b),
        Some(_) => return None,
        None => (s, ""),
    };
    if !(1..=5).contains(&a.len()) || !a.bytes().chain(b.bytes()).all(|n| n.is_ascii_digit()) {
        return None;
    }
    let fraction = b
        .bytes()
        .zip([100, 10, 1])
        .map(|(n, f)| u64::from(n - b'0') * f)
        .sum::<u64>();
    Some(a.parse::<u64>().ok()? * 1000 + fraction)
}

pub struct Row {
    pub ts: OffsetDateTime,
    pub status: u16,
    pub route: String,
    pub limit: String,
    pub ms: u64,
    pub source: Source,
}
pub enum Source {
    Security(IpAddr),
    Edge {
        class: String,
        blocked: bool,
        reached: bool,
        upstream_ms: Option<u64>,
        bytes: u64,
    },
}

pub fn security(line: &str) -> Option<Row> {
    if line.len() > MAX_LINE {
        return None;
    }
    let mut fields = [None; 7];
    for part in line.trim_end_matches('\n').split(' ') {
        let (key, value) = part.split_once('=')?;
        let i = match key {
            "ts" => 0,
            "ip" => 1,
            "method" => 2,
            "status" => 3,
            "route" => 4,
            "limiter" => 5,
            "rt" => 6,
            _ => return None,
        };
        if fields[i].replace(value).is_some() {
            return None;
        }
    }
    let [Some(ts), Some(ip), Some(verb), Some(status), Some(route), Some(limiter), Some(rt)] =
        fields
    else {
        return None;
    };
    let duration = rt.trim().parse::<f64>().ok()?;
    let status = status.parse().ok()?;
    if !method(verb)
        || !matches!(
            route,
            "other"
                | "auth"
                | "trap"
                | "admin"
                | "account"
                | "reading"
                | "discovery"
                | "static"
                | "monitoring"
                | "local_peer"
        )
        || !limit(limiter)
        || !(0.0..=3600.0).contains(&duration)
        || !(100..=599).contains(&status)
    {
        return None;
    }
    Some(Row {
        ts: timestamp(ts)?,
        status,
        route: route.into(),
        limit: limiter.into(),
        ms: (duration * 1000.0).round() as u64,
        source: Source::Security(ip.parse().ok()?),
    })
}

// Derive rejects duplicate keys, unknown fields and non-string values.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Raw {
    ts: String,
    class: String,
    route: String,
    method: String,
    allowed: String,
    status: String,
    limit: String,
    rt: String,
    urt: String,
    upstream_status: String,
    bytes: String,
}

pub fn edge(line: &str) -> Option<Row> {
    if line.len() > MAX_LINE || !line.trim_start().starts_with('{') {
        return None;
    }
    let r: Raw = serde_json::from_str(line).ok()?;
    let blocked = match r.allowed.as_str() {
        "0" => true,
        "1" => false,
        _ => return None,
    };
    if !method(&r.method)
        || !limit(&r.limit)
        || !matches!(
            r.route.as_str(),
            "other"
                | "auth"
                | "admin"
                | "operator"
                | "account"
                | "static"
                | "discovery"
                | "reading"
                | "relay"
        )
        || !matches!(
            (blocked, r.class.as_str()),
            (true, "scanner_candidate" | "unmatched")
                | (
                    false,
                    "crawler_claimed"
                        | "ai_crawler_claimed"
                        | "allowed_other"
                        | "monitoring"
                        | "local_peer"
                )
        )
        || !(1..=19).contains(&r.bytes.len())
        || !r.bytes.bytes().all(|n| n.is_ascii_digit())
    {
        return None;
    }
    let upstream_ms = match r.urt.as_str() {
        "" | "-" => None,
        s => Some(ms(s)?),
    };
    let reached = match r.upstream_status.as_str() {
        "" | "-" => upstream_ms.is_some(),
        s => {
            code(s)?;
            true
        }
    };
    Some(Row {
        ts: timestamp(&r.ts)?,
        status: code(&r.status)?,
        route: r.route,
        limit: r.limit,
        ms: ms(&r.rt)?,
        source: Source::Edge {
            class: r.class,
            blocked,
            reached,
            upstream_ms,
            bytes: r.bytes.parse().ok()?,
        },
    })
}
