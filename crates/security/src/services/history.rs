//! Standalone import of the VPS "IP BEHAVIOR" summary. No reconstruction
//! of events, timestamps, or joins with EDGE. Ignore paths, UA and top lists.
use super::intelligence::{percent, Breakdown, MAX_SOURCES};
use crate::domain::{Evidence, Geo, Networks};
use serde::Serialize;
use std::{collections::BTreeMap, net::IpAddr};

fn fields(text: &str, total: u64) -> Option<BTreeMap<&str, u64>> {
    let mut result = BTreeMap::new();
    let mut sum = 0u64;
    for pair in text.strip_prefix('{')?.strip_suffix('}')?.split(", ") {
        let (key, value) = pair.split_once(": ")?;
        let key = key.strip_prefix('\'')?.strip_suffix('\'')?;
        let n = value.parse().ok()?;
        if result.insert(key, n).is_some() {
            return None;
        }
        sum = sum.checked_add(n)?;
    }
    (sum == total).then_some(result)
}
fn parse(line: &str) -> Option<(IpAddr, Evidence)> {
    let (front, counts) = line.split_once(" status= ")?;
    let (statuses, flags) = counts.split_once(" flags= ")?;
    let mut parts = front.split_ascii_whitespace();
    let ip = parts.next()?.parse::<IpAddr>().ok()?.to_canonical();
    let mut number = |key: &str| -> Option<u64> {
        if parts.next()? != key {
            return None;
        }
        parts.next()?.parse().ok()
    };
    let requests = number("total=")?;
    let paths = number("unique_paths=")?;
    let rps = number("peak_rps=")?;
    let rpm = number("peak_rpm=")?;
    if requests == 0 || paths > requests || rps > rpm || rpm > requests || parts.next().is_some() {
        return None;
    }
    let status = fields(statuses, requests)?;
    if status
        .keys()
        .any(|k| k.len() != 3 || !matches!(k.parse::<u16>(), Ok(100..=599)))
    {
        return None;
    }
    let flags = fields(flags, requests)?;
    let hints = |k: &str| flags.get(k).copied().unwrap_or(0);
    Some((
        ip,
        Evidence {
            requests,
            unique_paths: Some(paths),
            peak_rpm: Some(rpm),
            http_404: status.get("404").copied().unwrap_or(0),
            probes: hints("SECURITY_PROBE").checked_add(hints("PROXY_PROBE"))?,
            automation_hints: hints("AUTOMATION"),
            ..Default::default()
        },
    ))
}

pub struct History {
    section: &'static str,
    active: bool,
    reading: bool,
    seen: bool,
    profiles: BTreeMap<IpAddr, Evidence>,
    total: Option<u64>,
    unique: Option<usize>,
    unparsed: Option<u64>,
    bad: bool,
}
#[derive(Serialize)]
pub struct HistoricalReport {
    pub schema: &'static str,
    pub section: &'static str,
    pub requests: u64,
    pub unparsed: Option<u64>,
    pub geo_state: &'static str,
    pub reported_sources: usize,
    pub profiled_request_percent: Option<f64>,
    pub profiled_sources: usize,
    pub profiled_requests: u64,
    pub unprofiled_requests: u64,
    pub db_epoch: Option<u64>,
    pub source: &'static str,
    pub traffic: Breakdown,
    pub note: &'static str,
}

impl History {
    pub fn new(https: bool) -> Self {
        Self {
            section: if https { "TOR HTTPS" } else { "GENERAL" },
            active: false,
            reading: false,
            seen: false,
            profiles: BTreeMap::new(),
            total: None,
            unique: None,
            unparsed: None,
            bad: false,
        }
    }
    pub fn ingest(&mut self, line: &str) {
        let s = line.trim();
        if matches!(s, "TOR HTTPS" | "GENERAL") {
            self.active = s == self.section;
            self.reading = false;
            if self.active {
                self.bad |= self.seen;
                self.seen = true;
            }
        } else if self.active {
            if s.starts_with("===") {
                self.reading = s == "=== IP BEHAVIOR ===";
            } else if let Some(text) = s.strip_prefix("TOTAL: ") {
                self.bad |= self.total.is_some();
                self.total = text.parse().ok();
                self.bad |= self.total.is_none();
            } else if let Some(text) = s.strip_prefix("UNIQUE IP: ") {
                self.bad |= self.unique.is_some();
                self.unique = text.parse().ok();
                self.bad |= self.unique.is_none();
            } else if let Some(text) = s.strip_prefix("UNPARSED: ") {
                self.bad |= self.unparsed.is_some();
                self.unparsed = text.parse().ok();
                self.bad |= self.unparsed.is_none();
            } else if self.reading && !s.is_empty() {
                if let Some((ip, data)) = parse(s) {
                    self.bad |= self.profiles.len() >= MAX_SOURCES
                        || self.profiles.insert(ip, data).is_some();
                } else {
                    self.bad = true;
                }
            } else if self.reading && line.is_empty() {
                self.bad = true;
            }
        }
    }
    pub fn get(&self, ip: IpAddr) -> Option<Evidence> {
        self.profiles.get(&ip.to_canonical()).copied()
    }
    pub fn finish(self, geo: Option<&Geo>, networks: &Networks) -> Option<HistoricalReport> {
        let requests = self.total?;
        let reported_sources = self.unique?;
        let included = self
            .profiles
            .values()
            .try_fold(0u64, |sum, item| sum.checked_add(item.requests))?;
        if self.bad
            || self.profiles.is_empty()
            || included > requests
            || self.profiles.len() > reported_sources
            || reported_sources as u64 > requests
        {
            return None;
        }
        let profiled_sources = self.profiles.len();
        let unprofiled_requests = requests - included;
        let omitted = reported_sources - profiled_sources;
        if omitted as u64 > unprofiled_requests || (omitted == 0 && unprofiled_requests > 0) {
            return None;
        }
        let mut traffic = Breakdown::default();
        for (ip, evidence) in self.profiles {
            traffic.profile(ip, geo, networks, &evidence);
        }
        traffic.unprofiled(unprofiled_requests);
        Some(HistoricalReport {
            schema: "tor.security_history.v1",
            section: self.section,
            requests,
            unparsed: self.unparsed,
            reported_sources,
            profiled_sources,
            profiled_requests: included,
            unprofiled_requests,
            profiled_request_percent: percent(included, requests),
            db_epoch: geo.map(Geo::version),
            geo_state: if geo.is_some() {
                "available"
            } else {
                "unavailable"
            },
            source: "https://ipinfo.io",
            traffic: traffic.finish(requests),
            note: concat!(
                "Only the IP BEHAVIOR subset is profiled. Other requests count as UNKNOWN. ",
                "404 and probe counts cover profiles only. No EDGE or window inference."
            ),
        })
    }
}
