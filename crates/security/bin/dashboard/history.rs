//! Non-overlapping historical aggregates; no cross-bucket unique counts.
mod months;
use super::{build, invalid, n, publish, read};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::BTreeMap, io, path::Path};
use time::OffsetDateTime;
use tor_security::{
    domain::{Geo, Networks},
    services::{input, intelligence::Intelligence, report::Edge, window::Window},
};

const DAY: u64 = 86400;
const GRACE: u64 = 900;

#[derive(Clone, Copy)]
struct Bucket {
    file: &'static str,
    seconds: u64,
    retention: u64,
    rotations: usize,
}

const DAILY: Bucket = Bucket {
    file: "history",
    seconds: DAY,
    retention: 730,
    rotations: 4,
};
const HOURLY: Bucket = Bucket {
    file: "history-hours",
    seconds: 3600,
    retention: 90 * 24,
    rotations: 2,
};
const QUARTER: Bucket = Bucket {
    file: "history-quarters",
    seconds: 900,
    retention: 30 * 96,
    rotations: 2,
};

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Day {
    requests: u64,
    external: u64,
    monitoring: u64,
    local: u64,
    edge_requests: u64,
    blocked: u64,
    forwarded_denials: u64,
    signals: u64,
    http_5xx: u64,
    peak_rpm: u64,
    sources: Option<u64>,
    p95_ms: Option<u64>,
    matched: bool,
    partial: bool,
}

impl Day {
    fn valid(&self) -> bool {
        self.external
            .checked_add(self.monitoring)
            .and_then(|n| n.checked_add(self.local))
            == Some(self.requests)
            && self.blocked <= self.edge_requests
            && self.forwarded_denials <= self.edge_requests
            && self.signals <= self.edge_requests
            && self.http_5xx <= self.requests
            && self.peak_rpm <= self.requests
            && self.sources.is_none_or(|n| n <= self.external)
            && (!self.matched || self.requests == self.edge_requests)
            && (self.matched || self.partial)
    }

    fn from_report(report: &Value) -> Option<Self> {
        let optional = |key| match report.get(key)? {
            Value::Null => Some(None),
            v => v.as_u64().map(Some),
        };
        let http_5xx = report
            .get("statuses")?
            .as_object()?
            .iter()
            .filter(|(key, _)| key.starts_with('5'))
            .try_fold(0u64, |total, (_, count)| total.checked_add(count.as_u64()?))?;
        let day = Self {
            requests: n(report, "requests")?,
            external: n(report, "external")?,
            monitoring: n(report, "monitoring")?,
            local: n(report, "local")?,
            edge_requests: n(report, "edge_requests")?,
            blocked: n(report, "blocked")?,
            forwarded_denials: n(report, "forwarded_denials")?,
            signals: n(report, "signals")?,
            http_5xx,
            peak_rpm: n(report, "peak_rpm")?,
            sources: optional("sources")?,
            p95_ms: optional("p95_ms")?,
            matched: report.get("matched")?.as_bool()?,
            partial: report.get("partial")?.as_bool()?,
        };
        day.valid().then_some(day)
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct History {
    version: u8,
    days: BTreeMap<u64, Day>,
}

impl History {
    fn empty() -> Self {
        Self {
            version: 1,
            days: BTreeMap::new(),
        }
    }

    fn valid(&self, end: u64, bucket: Bucket) -> bool {
        self.version == 1
            && self.days.len() <= bucket.retention as usize
            && self.days.iter().all(|(start, day)| {
                *start % bucket.seconds == 0
                    && start
                        .checked_add(bucket.seconds)
                        .is_some_and(|last| last <= end)
                    && day.valid()
            })
    }

    fn retain(&mut self, end: u64, bucket: Bucket) {
        let earliest = end.saturating_sub(bucket.retention * bucket.seconds);
        self.days.retain(|start, _| *start >= earliest);
    }
}

fn last_closed(now: u64, bucket: Bucket) -> Option<(u64, u64)> {
    let end = (now.checked_sub(GRACE)? / bucket.seconds) * bucket.seconds;
    Some((end.checked_sub(bucket.seconds)?, end))
}

fn recent(path: &Path, rotations: usize) -> io::Result<Vec<std::path::PathBuf>> {
    let mut paths = input::rotated(path)?;
    // Limit scan cost. Coverage refers only to the supplied rotations.
    Ok(paths.split_off(paths.len().saturating_sub(rotations)))
}

fn collect(end: u64, now: u64, bucket: Bucket) -> io::Result<Day> {
    let boundary = OffsetDateTime::from_unix_timestamp(end.try_into().map_err(|_| invalid())?)
        .map_err(|_| invalid())?;
    let security = recent(
        Path::new("/var/log/nginx/tor-security.log"),
        bucket.rotations,
    )?;
    let edge = recent(Path::new("/var/log/nginx/tor-edge.log"), bucket.rotations)?;
    let minutes = u32::try_from(bucket.seconds / 60).map_err(|_| invalid())?;
    let window = |count| {
        Window::new(boundary, minutes, count)
            .map(Window::with_exclusive_end)
            .ok_or_else(invalid)
    };
    let networks = Networks::default();
    let mut geo = Geo::open(Path::new("/var/lib/tor-security-geo/ipinfo_lite.mmdb")).ok();
    let mut previous = false;
    if geo.is_none() {
        geo = Geo::open(Path::new(
            "/var/lib/tor-security-geo/ipinfo_lite.previous.mmdb",
        ))
        .ok();
        previous = geo.is_some();
    }
    let mut security_report = Intelligence::new(window(security.len())?, geo.as_ref(), &networks);
    input::files(&security, |line| security_report.ingest(line))?;
    let mut security_report = security_report.finish();
    if previous {
        security_report.geo_state = "previous";
    }
    let mut edge_report = Edge::new(window(edge.len())?).with_effect();
    input::files(&edge, |line| edge_report.ingest(line))?;
    let security = serde_json::to_value(security_report).map_err(|_| invalid())?;
    let edge = serde_json::to_value(edge_report.finish()).map_err(|_| invalid())?;
    let report = build(&security, &edge, u64::from(minutes), now).ok_or_else(invalid)?;
    Day::from_report(&report).ok_or_else(invalid)
}

fn archive_bucket(dir: &Path, now: u64, bucket: Bucket) -> io::Result<()> {
    let (start, end) = last_closed(now, bucket).ok_or_else(invalid)?;
    let path = dir.join(format!("{}.json", bucket.file));
    let mut history: History = if path.try_exists()? {
        serde_json::from_value(read(&path)?).map_err(|_| invalid())?
    } else {
        History::empty()
    };
    if !history.valid(end, bucket) {
        return Err(invalid());
    }
    let mut changed = false;
    if !history.days.contains_key(&start) {
        // Never sum sliding reports. Coverage flags remain on the snapshot.
        let day = collect(end, now, bucket)?;
        history.days.insert(start, day);
        changed = true;
    }
    if bucket.file == DAILY.file {
        if let Some(candidate) = backfill_candidate(now, end) {
            if !history.days.contains_key(&candidate) {
                let longer = Bucket {
                    rotations: 8,
                    ..DAILY
                };
                // Do not turn unavailable old logs into a zero-traffic day.
                // Recover only nonempty, matched, not-explicitly-partial days.
                if let Ok(day) = collect(candidate + DAY, now, longer) {
                    if day.requests > 0 && day.matched && !day.partial {
                        history.days.insert(candidate, day);
                        changed = true;
                    }
                }
            }
        }
    }
    if !changed {
        return Ok(());
    }
    history.retain(end, bucket);
    let value = serde_json::to_value(history).map_err(|_| invalid())?;
    publish(dir, bucket.file, &value)
}

// At most one missing older day per scheduled hour, rotating across the
// previous six days. No unbounded rescanning or inferred zero buckets.
fn backfill_candidate(now: u64, daily_end: u64) -> Option<u64> {
    if now / 900 % 4 != 1 {
        return None;
    }
    daily_end.checked_sub((2 + now / 3600 % 6) * DAY)
}

pub(super) fn archive(dir: &Path, now: u64) -> io::Result<()> {
    let mut failed = false;
    for bucket in [DAILY, HOURLY, QUARTER] {
        if archive_bucket(dir, now, bucket).is_err() {
            failed = true;
        }
    }
    if let Some((_, end)) = last_closed(now, DAILY) {
        if months::archive(dir, end).is_err() {
            failed = true;
        }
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
    fn day_is_finalized_after_grace_and_not_at_midnight() {
        assert_eq!(last_closed(3 * DAY + 899, DAILY), Some((DAY, 2 * DAY)));
        assert_eq!(last_closed(3 * DAY + 900, DAILY), Some((2 * DAY, 3 * DAY)));
        assert_eq!(last_closed(100, DAILY), None);
    }

    #[test]
    fn short_buckets_have_distinct_boundaries_and_retention() {
        let now = 3 * DAY + 1800;
        assert_eq!(last_closed(now, HOURLY), Some((3 * DAY - 3600, 3 * DAY)));
        assert_eq!(last_closed(now, QUARTER), Some((3 * DAY, 3 * DAY + 900)));
        assert_eq!(HOURLY.retention * HOURLY.seconds, 90 * DAY);
        assert_eq!(QUARTER.retention * QUARTER.seconds, 30 * DAY);
    }

    #[test]
    fn backfill_is_bounded_to_six_older_days() {
        let end = 20 * DAY;
        let candidates = (0..24)
            .filter_map(|quarter| backfill_candidate(end + quarter * 900, end))
            .collect::<std::collections::BTreeSet<_>>();
        assert_eq!(candidates.len(), 6);
        assert_eq!(candidates.first(), Some(&(end - 7 * DAY)));
        assert_eq!(candidates.last(), Some(&(end - 2 * DAY)));
    }

    #[test]
    fn day_retention_is_calendar_based_even_with_gaps() {
        let mut history = History::empty();
        let day = || Day {
            requests: 4,
            external: 1,
            monitoring: 3,
            local: 0,
            edge_requests: 4,
            blocked: 1,
            forwarded_denials: 0,
            signals: 0,
            http_5xx: 0,
            peak_rpm: 4,
            sources: Some(1),
            p95_ms: Some(100),
            matched: true,
            partial: false,
        };
        history.days.insert(DAY, day());
        history.days.insert(3 * DAY, day());
        history.days.insert(732 * DAY, day());
        history.retain(733 * DAY, DAILY);
        assert!(history.valid(733 * DAY, DAILY));
        assert_eq!(
            history.days.keys().copied().collect::<Vec<_>>(),
            vec![3 * DAY, 732 * DAY]
        );
    }
}
