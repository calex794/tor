//! Offline aggregate report. An address is a network source, never a person.
use super::{
    logs::{self, Source},
    window::{add, Latency, Summary, Timing, Window},
};
use crate::domain::{Activity, Evidence, Geo, Network, Networks};
use serde::Serialize;
use std::{collections::BTreeMap, net::IpAddr};

pub fn percent(n: u64, d: u64) -> Option<f64> {
    (d != 0).then(|| (10_000.0 * n as f64 / d as f64).round() / 100.0)
}

pub(super) const MAX_SOURCES: usize = 4096;
const MAX_ASNS: usize = 4096;
pub(super) const MAX_MINUTE_BUCKETS: usize = 262_144;

#[derive(Default)]
pub(super) struct SourceProfile {
    pub(super) evidence: Evidence,
    minute_counts: BTreeMap<i64, u64>,
    rate_incomplete: bool,
}

impl SourceProfile {
    pub(super) fn observe(&mut self, status: u16, trap: bool, minute: i64, remaining: &mut usize) {
        self.evidence.observe(status, trap);
        if self.rate_incomplete {
            return;
        }
        use std::collections::btree_map::Entry;
        let count = match self.minute_counts.entry(minute) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) if *remaining > 0 => {
                *remaining -= 1;
                entry.insert(0)
            }
            Entry::Vacant(_) => {
                // A missing minute could contain the true peak. Never publish
                // or classify using a partial per-source peak.
                self.rate_incomplete = true;
                self.evidence.peak_rpm = None;
                return;
            }
        };
        add(count, 1);
        self.evidence.peak_rpm = Some(self.evidence.peak_rpm.unwrap_or(0).max(*count));
    }
}

#[derive(Default, Serialize)]
pub struct SourceRateCoverage {
    pub minute_bucket_limit: usize,
    pub used_minute_buckets: usize,
    pub complete_sources: usize,
    pub incomplete_sources: usize,
    pub max_observed_source_rpm: Option<u64>,
    pub burst_sources: usize,
}
const UNKNOWN: &str = "UNKNOWN";
const OTHER: &str = "OTHER";

#[derive(Default, Debug, Serialize)]
pub struct Group {
    pub requests: u64,
    pub tracked_sources: u64,
    pub request_percent: Option<f64>,
    pub scanner_source_requests: u64,
    pub scanner_candidate_source_requests: u64,
    pub error_heavy_source_requests: u64,
    pub rate_observed_sources: u64,
    pub max_observed_source_rpm: Option<u64>,
    pub burst_sources: u64,
    pub burst_source_requests: u64,
    pub http_404: u64,
    pub trap_hits: u64,
}
impl Group {
    fn record(&mut self, evidence: &Evidence, tracked: bool) {
        add(&mut self.requests, evidence.requests);
        if tracked {
            if let Some(peak) = evidence.peak_rpm {
                add(&mut self.rate_observed_sources, 1);
                self.max_observed_source_rpm =
                    Some(self.max_observed_source_rpm.unwrap_or(0).max(peak));
            }
            if evidence.is_burst() {
                add(&mut self.burst_sources, 1);
                add(&mut self.burst_source_requests, evidence.requests);
            }
            match evidence.classify() {
                Activity::Scanner => add(&mut self.scanner_source_requests, evidence.requests),
                Activity::ScannerCandidate => {
                    add(
                        &mut self.scanner_candidate_source_requests,
                        evidence.requests,
                    );
                }
                Activity::ErrorHeavy => {
                    add(&mut self.error_heavy_source_requests, evidence.requests);
                }
                _ => {}
            }
        }
        add(&mut self.tracked_sources, u64::from(tracked));
        add(&mut self.http_404, evidence.http_404);
        add(&mut self.trap_hits, evidence.probes);
    }
}

#[derive(Default, Serialize)]
pub struct AsnGroup {
    pub organization: Option<String>,
    #[serde(flatten)]
    pub totals: Group,
}

struct Classification {
    country: Option<String>,
    continent: Option<String>,
    asn: Option<u32>,
    organization: Option<String>,
    network: Network,
    failed: bool,
}
impl Classification {
    fn lookup(geo: Option<&Geo>, networks: &Networks, ip: IpAddr) -> Self {
        let result = geo.map(|db| db.lookup(ip)).transpose();
        let failed = result.is_err();
        let loc = result.ok().flatten().flatten();
        let asn = loc.as_ref().and_then(|l| l.asn);
        let code = |v: &String| v.len() == 2 && v.bytes().all(|b| b.is_ascii_uppercase());
        let country = loc
            .as_ref()
            .and_then(|l| l.country_code.clone())
            .filter(code);
        let continent = loc
            .as_ref()
            .and_then(|l| l.continent_code.clone())
            .filter(code);
        let organization = loc
            .and_then(|l| l.organization)
            .filter(|s| !s.is_empty() && s.len() <= 256 && !s.chars().any(char::is_control));
        Self {
            country,
            continent,
            asn,
            organization,
            network: networks.classify(asn),
            failed,
        }
    }
}

#[derive(Default, Serialize)]
pub struct Breakdown {
    pub top_asns: Vec<String>,
    pub scanner_source_request_percent: Option<f64>,
    pub by_country: BTreeMap<String, Group>,
    pub by_continent: BTreeMap<String, Group>,
    pub by_asn: BTreeMap<String, AsnGroup>,
    pub by_network: BTreeMap<Network, Group>,
    pub by_activity: BTreeMap<Activity, Group>,
    pub geo_lookup_error_requests: u64,
    pub asn_overflow_requests: u64,
}
impl Breakdown {
    pub(super) fn profile(
        &mut self,
        ip: IpAddr,
        geo: Option<&Geo>,
        networks: &Networks,
        evidence: &Evidence,
    ) {
        self.record(Classification::lookup(geo, networks, ip), evidence, true);
    }
    pub(super) fn unprofiled(&mut self, requests: u64) {
        if requests > 0 {
            self.record(
                Classification {
                    country: None,
                    continent: None,
                    asn: None,
                    organization: None,
                    network: Network::Unknown,
                    failed: false,
                },
                &Evidence {
                    requests,
                    ..Default::default()
                },
                false,
            );
        }
    }
    pub(super) fn finish(mut self, requests: u64) -> Self {
        for g in self
            .by_country
            .values_mut()
            .chain(self.by_continent.values_mut())
            .chain(self.by_network.values_mut())
            .chain(self.by_activity.values_mut())
            .chain(self.by_asn.values_mut().map(|a| &mut a.totals))
        {
            g.request_percent = percent(g.requests, requests);
        }
        let mut ranked: Vec<_> = self
            .by_asn
            .iter()
            .filter(|(key, _)| key.starts_with("AS"))
            .map(|(key, group)| (std::cmp::Reverse(group.totals.requests), key))
            .collect();
        ranked.sort_unstable();
        self.top_asns = ranked
            .into_iter()
            .take(10)
            .map(|(_, key)| key.clone())
            .collect();
        let scanned = self
            .by_activity
            .get(&Activity::Scanner)
            .map_or(0, |g| g.requests);
        self.scanner_source_request_percent = percent(scanned, requests);
        self
    }

    fn record(&mut self, class: Classification, evidence: &Evidence, tracked: bool) {
        let country = class.country.as_deref().unwrap_or(UNKNOWN);
        self.by_country
            .entry(country.into())
            .or_default()
            .record(evidence, tracked);
        self.by_continent
            .entry(class.continent.unwrap_or_else(|| UNKNOWN.into()))
            .or_default()
            .record(evidence, tracked);
        let asn = class
            .asn
            .map_or_else(|| UNKNOWN.into(), |n| format!("AS{n}"));
        // UNKNOWN and OTHER are reserved, so real ASN cardinality has a hard bound.
        let overflow = class.asn.is_some()
            && !self.by_asn.contains_key(&asn)
            && self.by_asn.len()
                - usize::from(self.by_asn.contains_key(UNKNOWN))
                - usize::from(self.by_asn.contains_key(OTHER))
                >= MAX_ASNS;
        let key = if overflow { OTHER.into() } else { asn };
        let group = self.by_asn.entry(key).or_default();
        if overflow {
            add(&mut self.asn_overflow_requests, evidence.requests);
        } else if group.organization.is_none() {
            group.organization = class.organization;
        }
        group.totals.record(evidence, tracked);
        self.by_network
            .entry(class.network)
            .or_default()
            .record(evidence, tracked);
        let activity = if tracked {
            evidence.classify()
        } else {
            Activity::Unknown
        };
        self.by_activity
            .entry(activity)
            .or_default()
            .record(evidence, tracked);
        if class.failed {
            add(&mut self.geo_lookup_error_requests, evidence.requests);
        }
    }
}

#[derive(Serialize)]
pub struct IntelligenceReport {
    pub schema: &'static str,
    #[serde(flatten)]
    pub summary: Summary,
    pub request_time: Option<Timing>,
    pub db_epoch: Option<u64>,
    pub geo_state: &'static str,
    pub source: &'static str,
    pub monitoring_requests: u64,
    pub non_monitoring_requests: u64,
    pub local_peer_requests: u64,
    pub profile_requests: u64,
    pub distinct_sources: Option<usize>,
    pub tracked_sources: usize,
    pub untracked_source_requests: u64,
    pub source_rate: SourceRateCoverage,
    #[serde(flatten)]
    pub breakdown: Breakdown,
    pub activity_note: &'static str,
    pub privacy: &'static str,
}

pub struct Intelligence<'a> {
    window: Window,
    geo: Option<&'a Geo>,
    networks: &'a Networks,
    sources: BTreeMap<IpAddr, SourceProfile>,
    remaining_minute_buckets: usize,
    latency: Latency,
    untracked: u64,
    monitoring: u64,
    local_peer: u64,
    breakdown: Breakdown,
}
impl<'a> Intelligence<'a> {
    pub fn new(window: Window, geo: Option<&'a Geo>, networks: &'a Networks) -> Self {
        Self {
            window,
            geo,
            networks,
            sources: BTreeMap::new(),
            remaining_minute_buckets: MAX_MINUTE_BUCKETS,
            latency: Latency::default(),
            untracked: 0,
            monitoring: 0,
            local_peer: 0,
            breakdown: Breakdown::default(),
        }
    }
    pub fn ingest(&mut self, line: &str) {
        let row = logs::security(line);
        if self.window.accept(row.as_ref()).is_none() {
            return;
        }
        let Some(row) = row else { return };
        let Source::Security(ip) = row.source else {
            return;
        };
        self.latency.record(row.ms);
        // Infrastructure is counted in the window, not in external source
        // profiles. Other requests from the same IP still get evaluated.
        if row.route == "monitoring" {
            add(&mut self.monitoring, 1);
            return;
        }
        if row.route == "local_peer" {
            add(&mut self.local_peer, 1);
            return;
        }
        let ip = ip.to_canonical();
        let trap = row.route == "trap";
        let minute = row.ts.unix_timestamp().div_euclid(60);
        if let Some(profile) = self.sources.get_mut(&ip) {
            profile.observe(row.status, trap, minute, &mut self.remaining_minute_buckets);
        } else if self.sources.len() < MAX_SOURCES {
            let mut profile = SourceProfile::default();
            profile.observe(row.status, trap, minute, &mut self.remaining_minute_buckets);
            self.sources.insert(ip, profile);
        } else {
            // Preserve request totals and geography even when source tracking fills.
            // No claim about the number or behavior of untracked addresses.
            add(&mut self.untracked, 1);
            let mut evidence = Evidence::default();
            evidence.observe(row.status, trap);
            let class = Classification::lookup(self.geo, self.networks, ip);
            self.breakdown.record(class, &evidence, false);
        }
    }
    pub fn finish(mut self) -> IntelligenceReport {
        let tracked_sources = self.sources.len();
        let mut source_rate = SourceRateCoverage {
            minute_bucket_limit: MAX_MINUTE_BUCKETS,
            used_minute_buckets: MAX_MINUTE_BUCKETS - self.remaining_minute_buckets,
            ..Default::default()
        };
        for (ip, profile) in self.sources {
            let evidence = profile.evidence;
            if let Some(peak) = evidence.peak_rpm {
                source_rate.complete_sources += 1;
                source_rate.max_observed_source_rpm =
                    Some(source_rate.max_observed_source_rpm.unwrap_or(0).max(peak));
                source_rate.burst_sources += usize::from(evidence.is_burst());
            } else {
                source_rate.incomplete_sources += 1;
            }
            self.breakdown
                .profile(ip, self.geo, self.networks, &evidence);
        }
        let summary = self.window.finish();
        let non_monitoring_requests = summary.requests.saturating_sub(self.monitoring);
        let profile_requests = non_monitoring_requests.saturating_sub(self.local_peer);
        IntelligenceReport {
            schema: "tor.security_intelligence.v1",
            request_time: self.latency.finish(),
            breakdown: self.breakdown.finish(profile_requests),
            monitoring_requests: self.monitoring,
            non_monitoring_requests,
            local_peer_requests: self.local_peer,
            profile_requests,
            summary,
            db_epoch: self.geo.map(Geo::version),
            geo_state: if self.geo.is_some() {
                "available"
            } else {
                "unavailable"
            },
            source: "https://ipinfo.io",
            distinct_sources: (self.untracked == 0).then_some(tracked_sources),
            tracked_sources,
            untracked_source_requests: self.untracked,
            source_rate,
            activity_note: "Source estimates exclude marked monitoring and local peer requests, not all historical internal traffic. Behavior policy v2: sparse traps, error-heavy sources and bursts are reported separately. Source classifications are signals, not proof or blocking decisions. Rate coverage is limited to complete tracked profiles. Untracked sources are UNKNOWN.",
            privacy: "Aggregate only. SECURITY and EDGE totals may overlap.",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::logs::timestamp;

    fn window() -> Window {
        Window::new(timestamp("2026-12-20T12:00:00Z").unwrap(), 10080, 1).unwrap()
    }
    fn line(ip: &str, route: &str) -> String {
        format!("ts=2026-12-20T11:59:30Z ip={ip} method=GET status=404 route={route} limiter=- rt=0.07\n")
    }

    #[test]
    fn missing_geo_preserves_totals_without_inventing_identity() {
        let networks = Networks::default();
        let mut report = Intelligence::new(window(), None, &networks);
        for _ in 0..8 {
            report.ingest(&line("192.0.2.1", "trap"));
        }
        for _ in 0..100 {
            report.ingest(&line("2001:db8::1", "reading"));
        }
        report.ingest(&line("::ffff:192.0.2.1", "trap"));
        report.ingest("torn");
        let out = report.finish();
        assert_eq!(out.summary.requests, 109);
        assert_eq!(out.summary.invalid_lines, 1);
        assert_eq!(out.distinct_sources, Some(2));
        assert_eq!(out.breakdown.by_country[UNKNOWN].requests, 109);
        assert_eq!(out.breakdown.by_activity[&Activity::Scanner].requests, 9);
        assert_eq!(
            out.breakdown.by_activity[&Activity::ErrorHeavy].requests,
            100
        );
        assert_eq!(out.breakdown.by_network[&Network::Unknown].requests, 109);
        let json = serde_json::to_string(&out).unwrap();
        assert!(!json.contains("192.0.2.1") && !json.contains("2001:db8::1"));
    }

    #[test]
    fn rate_counts_unsorted_minutes_and_invalidates_partial_peaks() {
        let mut profile = SourceProfile::default();
        let mut remaining = 2;
        for minute in [5, 6, 5, 6, 5] {
            profile.observe(200, false, minute, &mut remaining);
        }
        assert_eq!(remaining, 0);
        assert_eq!(profile.evidence.peak_rpm, Some(3));
        profile.observe(200, false, 7, &mut remaining);
        profile.observe(200, false, 5, &mut remaining);
        assert_eq!(profile.evidence.peak_rpm, None);
        assert_eq!(profile.evidence.requests, 7);
        assert_eq!(profile.minute_counts.len(), 2);
    }

    #[test]
    fn individual_bursts_are_not_confused_with_global_load() {
        let networks = Networks::default();
        let mut report = Intelligence::new(window(), None, &networks);
        let busy = line("192.0.2.1", "static").replace("status=404", "status=200");
        for _ in 0..120 {
            report.ingest(&busy);
        }
        for n in 1..=120 {
            let row = line(&format!("198.51.100.{n}"), "reading")
                .replace("status=404", "status=200");
            report.ingest(&row);
        }
        let out = report.finish();
        assert_eq!(out.summary.peak_rpm(), 240);
        assert_eq!(out.source_rate.max_observed_source_rpm, Some(120));
        assert_eq!(out.source_rate.burst_sources, 1);
        assert_eq!(out.source_rate.complete_sources, 121);
        assert_eq!(out.source_rate.used_minute_buckets, 121);
        assert_eq!(out.breakdown.by_activity[&Activity::Burst].requests, 120);
        assert_eq!(out.breakdown.by_activity[&Activity::Unknown].requests, 120);
        assert_eq!(out.breakdown.by_country[UNKNOWN].burst_sources, 1);
        assert_eq!(out.breakdown.by_country[UNKNOWN].burst_source_requests, 120);
    }

    #[test]
    fn rate_budget_does_not_drop_request_counts_or_invent_peaks() {
        let networks = Networks::default();
        let mut report = Intelligence::new(window(), None, &networks);
        report.remaining_minute_buckets = 1;
        report.ingest(&line("192.0.2.1", "trap"));
        report.ingest(&line("192.0.2.2", "trap"));
        report.ingest(&line("192.0.2.1", "trap"));
        let out = report.finish();
        assert_eq!(out.summary.requests, 3);
        assert_eq!(out.source_rate.complete_sources, 1);
        assert_eq!(out.source_rate.incomplete_sources, 1);
        assert_eq!(out.source_rate.max_observed_source_rpm, Some(2));
        assert_eq!(out.breakdown.by_country[UNKNOWN].rate_observed_sources, 1);
        assert_eq!(out.breakdown.by_country[UNKNOWN].trap_hits, 3);
    }

    #[test]
    fn distributed_probes_remain_visible_without_promoting_all_errors_to_scans() {
        let networks = Networks::default();
        let mut report = Intelligence::new(window(), None, &networks);
        for n in 1..=15 {
            report.ingest(&line(&format!("192.0.2.{n}"), "trap"));
        }
        for _ in 0..100 {
            report.ingest(&line("198.51.100.1", "other"));
        }
        let healthy = line("198.51.100.2", "reading").replace("status=404", "status=200");
        for _ in 0..100 {
            report.ingest(&healthy);
        }
        let out = report.finish();
        let d = &out.breakdown;
        assert_eq!(out.summary.requests, 215);
        assert_eq!(d.by_activity[&Activity::ScannerCandidate].requests, 15);
        assert_eq!(d.by_activity[&Activity::ErrorHeavy].requests, 100);
        assert_eq!(d.by_activity[&Activity::Unknown].requests, 100);
        assert_eq!(d.by_country[UNKNOWN].scanner_candidate_source_requests, 15);
        assert_eq!(d.by_country[UNKNOWN].error_heavy_source_requests, 100);
        assert_eq!(d.by_country[UNKNOWN].trap_hits, 15);
        assert_eq!(d.scanner_source_request_percent, Some(0.0));
        let json = serde_json::to_string(&out).unwrap();
        assert!(json.contains("SCANNER_CANDIDATE") && json.contains("ERROR_HEAVY"));
        assert!(!json.contains("192.0.2.") && !json.contains("198.51.100."));
    }

    #[test]
    fn monitoring_is_separate_even_when_same_peer_also_scans() {
        let networks = Networks::default();
        let mut report = Intelligence::new(window(), None, &networks);
        for _ in 0..100 {
            report.ingest(&line("192.0.2.1", "monitoring"));
        }
        report.ingest(&line("192.0.2.2", "monitoring"));
        for _ in 0..50 {
            report.ingest(&line("192.0.2.1", "local_peer"));
        }
        report.ingest(&line("192.0.2.3", "local_peer"));
        for _ in 0..8 {
            report.ingest(&line("192.0.2.1", "trap"));
        }
        let out = report.finish();
        assert_eq!(out.summary.requests, 160);
        assert_eq!(out.monitoring_requests, 101);
        assert_eq!(out.non_monitoring_requests, 59);
        assert_eq!(out.local_peer_requests, 51);
        assert_eq!(out.profile_requests, 8);
        assert_eq!(out.distinct_sources, Some(1));
        assert_eq!(out.breakdown.by_country[UNKNOWN].requests, 8);
        assert_eq!(out.breakdown.by_activity[&Activity::Scanner].requests, 8);
        assert_eq!(out.breakdown.scanner_source_request_percent, Some(100.0));
    }

    #[test]
    fn source_overflow_is_explicit_and_never_loses_request_totals() {
        let networks = Networks::default();
        let mut report = Intelligence::new(window(), None, &networks);
        for n in 1..=MAX_SOURCES + 1 {
            report.ingest(&line(&format!("2001:db8::{n:x}"), "reading"));
        }
        report.ingest(&line("2001:db8::1001", "trap"));
        let out = report.finish();
        assert_eq!(out.distinct_sources, None);
        assert_eq!(out.tracked_sources, MAX_SOURCES);
        assert_eq!(out.untracked_source_requests, 2);
        assert_eq!(
            out.breakdown.by_country[UNKNOWN].requests,
            (MAX_SOURCES + 2) as u64
        );
        assert_eq!(out.summary.requests, (MAX_SOURCES + 2) as u64);
        assert_eq!(
            out.breakdown.by_activity[&Activity::Unknown].requests,
            out.summary.requests
        );
    }

    #[test]
    fn asn_overflow_preserves_unknown_and_counts() {
        let mut breakdown = Breakdown::default();
        let evidence = Evidence {
            requests: 2,
            ..Evidence::default()
        };
        for n in 1..=MAX_ASNS + 1 {
            breakdown.record(
                Classification {
                    country: Some("ZZ".into()),
                    continent: None,
                    asn: Some(n as u32),
                    organization: Some("Synthetic".into()),
                    network: Network::Unknown,
                    failed: false,
                },
                &evidence,
                true,
            );
        }
        breakdown.record(
            Classification {
                country: None,
                continent: None,
                asn: None,
                organization: None,
                network: Network::Unknown,
                failed: true,
            },
            &evidence,
            false,
        );
        assert_eq!(breakdown.by_asn.len(), MAX_ASNS + 2);
        assert_eq!(breakdown.by_asn[OTHER].totals.requests, 2);
        assert_eq!(breakdown.by_asn[UNKNOWN].totals.requests, 2);
        assert_eq!(breakdown.asn_overflow_requests, 2);
        assert_eq!(breakdown.geo_lookup_error_requests, 2);
    }
}
