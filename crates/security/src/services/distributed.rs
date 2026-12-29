//! Offline correlation of trap events. Co-occurrence is not proof of coordination.
use super::window::add;
use crate::domain::Geo;
use serde::Serialize;
use std::{cmp::Reverse, collections::BTreeMap, net::IpAddr};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};

const WINDOW_MINUTES: u32 = 5;
const WINDOW_SECONDS: i64 = 300;
const MIN_SOURCES: usize = 3;
const MIN_TRAP_HITS: u64 = 3;
const MAX_SOURCE_WINDOWS: usize = 65_536;
const MAX_REPORTED_WINDOWS: usize = 20;
const MAX_REPORTED_ASNS: usize = 10;

#[derive(Default)]
struct Bucket {
    trap_hits: u64,
    untracked_trap_hits: u64,
    sources: BTreeMap<IpAddr, u64>,
}

#[derive(Default, Serialize)]
pub struct AsnProbes {
    pub asn: u32,
    pub observed_sources: usize,
    pub trap_hits: u64,
}

#[derive(Serialize)]
pub struct ProbeWindow {
    pub start_utc: String,
    pub trap_hits: u64,
    pub observed_sources: usize,
    pub untracked_trap_hits: u64,
    pub distinct_source_count_complete: bool,
    pub known_asns: usize,
    pub unknown_asn_sources: usize,
    pub unknown_asn_trap_hits: u64,
    pub asn_groups_omitted: usize,
    pub top_asns: Vec<AsnProbes>,
}

#[derive(Serialize)]
pub struct DistributedReport {
    pub window_minutes: u32,
    pub min_sources: usize,
    pub min_trap_hits: u64,
    pub source_window_limit: usize,
    pub source_windows_used: usize,
    pub observed_windows: usize,
    pub incomplete_windows: usize,
    pub untracked_trap_hits: u64,
    pub max_observed_sources_in_window: usize,
    pub max_trap_hits_in_window: u64,
    pub signal_windows: usize,
    pub signal_windows_omitted: usize,
    pub top_windows: Vec<ProbeWindow>,
}

pub(super) struct DistributedProbes {
    windows: BTreeMap<i64, Bucket>,
    remaining: usize,
}

impl Default for DistributedProbes {
    fn default() -> Self {
        Self {
            windows: BTreeMap::new(),
            remaining: MAX_SOURCE_WINDOWS,
        }
    }
}

impl DistributedProbes {
    pub(super) fn observe(&mut self, ts: OffsetDateTime, ip: IpAddr) {
        let start = ts.unix_timestamp().div_euclid(WINDOW_SECONDS) * WINDOW_SECONDS;
        let bucket = self.windows.entry(start).or_default();
        add(&mut bucket.trap_hits, 1);
        use std::collections::btree_map::Entry;
        match bucket.sources.entry(ip.to_canonical()) {
            Entry::Occupied(mut entry) => add(entry.get_mut(), 1),
            Entry::Vacant(entry) if self.remaining > 0 => {
                self.remaining -= 1;
                entry.insert(1);
            }
            Entry::Vacant(_) => add(&mut bucket.untracked_trap_hits, 1),
        }
    }

    pub(super) fn finish(self, geo: Option<&Geo>) -> DistributedReport {
        self.finish_with(|ip| geo.and_then(|db| db.lookup(ip).ok().flatten()?.asn))
    }

    fn finish_with(self, mut asn_for: impl FnMut(IpAddr) -> Option<u32>) -> DistributedReport {
        let mut report = DistributedReport {
            window_minutes: WINDOW_MINUTES,
            min_sources: MIN_SOURCES,
            min_trap_hits: MIN_TRAP_HITS,
            source_window_limit: MAX_SOURCE_WINDOWS,
            source_windows_used: MAX_SOURCE_WINDOWS - self.remaining,
            observed_windows: self.windows.len(),
            incomplete_windows: 0,
            untracked_trap_hits: 0,
            max_observed_sources_in_window: 0,
            max_trap_hits_in_window: 0,
            signal_windows: 0,
            signal_windows_omitted: 0,
            top_windows: Vec::new(),
        };
        let mut signals = Vec::new();
        for (start, bucket) in self.windows {
            let distinct = bucket.sources.len();
            report.max_observed_sources_in_window =
                report.max_observed_sources_in_window.max(distinct);
            report.max_trap_hits_in_window = report.max_trap_hits_in_window.max(bucket.trap_hits);
            add(&mut report.untracked_trap_hits, bucket.untracked_trap_hits);
            report.incomplete_windows += usize::from(bucket.untracked_trap_hits > 0);
            if distinct >= MIN_SOURCES && bucket.trap_hits >= MIN_TRAP_HITS {
                signals.push((start, bucket));
            }
        }
        // Rank before doing geo lookups. The number of windows is bounded by the
        // report interval, and total address/window memberships by the budget.
        signals.sort_unstable_by_key(|(start, bucket)| {
            (
                Reverse(bucket.trap_hits),
                Reverse(bucket.sources.len()),
                *start,
            )
        });
        report.signal_windows = signals.len();
        report.signal_windows_omitted = signals.len().saturating_sub(MAX_REPORTED_WINDOWS);
        for (start, bucket) in signals.into_iter().take(MAX_REPORTED_WINDOWS) {
            let mut asns: BTreeMap<u32, AsnProbes> = BTreeMap::new();
            let mut unknown_asn_sources = 0;
            let mut unknown_asn_trap_hits = 0;
            let observed_sources = bucket.sources.len();
            for (ip, hits) in bucket.sources {
                if let Some(asn) = asn_for(ip) {
                    let group = asns.entry(asn).or_default();
                    group.asn = asn;
                    group.observed_sources += 1;
                    add(&mut group.trap_hits, hits);
                } else {
                    unknown_asn_sources += 1;
                    add(&mut unknown_asn_trap_hits, hits);
                }
            }
            let known_asns = asns.len();
            let mut top_asns: Vec<_> = asns.into_values().collect();
            top_asns.sort_unstable_by_key(|a| {
                (Reverse(a.trap_hits), Reverse(a.observed_sources), a.asn)
            });
            let asn_groups_omitted = known_asns.saturating_sub(MAX_REPORTED_ASNS);
            top_asns.truncate(MAX_REPORTED_ASNS);
            report.top_windows.push(ProbeWindow {
                start_utc: OffsetDateTime::from_unix_timestamp(start)
                    .expect("validated window")
                    .format(&Rfc3339)
                    .expect("validated timestamp"),
                trap_hits: bucket.trap_hits,
                observed_sources,
                untracked_trap_hits: bucket.untracked_trap_hits,
                distinct_source_count_complete: bucket.untracked_trap_hits == 0,
                known_asns,
                unknown_asn_sources,
                unknown_asn_trap_hits,
                asn_groups_omitted,
                top_asns,
            });
        }
        report
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::logs::timestamp;

    fn ip(n: u8) -> IpAddr {
        IpAddr::from([192, 0, 2, n])
    }

    #[test]
    fn one_source_is_not_distributed_even_with_many_probes() {
        let mut probes = DistributedProbes::default();
        let ts = timestamp("2026-12-20T11:59:30Z").unwrap();
        for _ in 0..100 {
            probes.observe(ts, ip(1));
        }
        let report = probes.finish(None);
        assert_eq!(report.signal_windows, 0);
        assert_eq!(report.max_trap_hits_in_window, 100);
        assert_eq!(report.max_observed_sources_in_window, 1);
    }

    #[test]
    fn co_occurrence_has_exact_distinct_sources_and_asn_counts() {
        let mut probes = DistributedProbes::default();
        let ts = timestamp("2026-12-20T11:59:59Z").unwrap();
        let previous = timestamp("2026-12-20T11:55:00Z").unwrap();
        let next = timestamp("2026-12-20T12:00:00Z").unwrap();
        for n in [1, 2, 1, 3, 1, 2, 3] {
            probes.observe(ts, ip(n));
        }
        probes.observe(previous, "::ffff:192.0.2.1".parse().unwrap());
        for n in 4..=5 {
            probes.observe(next, ip(n));
        }
        let report = probes.finish_with(|addr| match addr {
            a if a == ip(1) || a == ip(2) => Some(64512),
            _ => None,
        });
        assert_eq!(report.observed_windows, 2);
        assert_eq!(report.signal_windows, 1);
        assert_eq!(report.source_windows_used, 5);
        let window = &report.top_windows[0];
        assert_eq!(window.start_utc, "2026-12-20T11:55:00Z");
        assert_eq!(window.observed_sources, 3);
        assert_eq!(window.trap_hits, 8);
        assert_eq!(window.known_asns, 1);
        assert_eq!(window.top_asns[0].observed_sources, 2);
        assert_eq!(window.top_asns[0].trap_hits, 6);
        assert_eq!(window.unknown_asn_sources, 1);
        assert_eq!(window.unknown_asn_trap_hits, 2);
        assert!(window.distinct_source_count_complete);
        let json = serde_json::to_string(&report).unwrap();
        assert!(!json.contains("192.0.2."));
    }

    #[test]
    fn exhausted_budget_retains_hits_and_reports_a_lower_bound() {
        let mut probes = DistributedProbes {
            remaining: 3,
            ..Default::default()
        };
        let ts = timestamp("2026-12-20T11:59:00Z").unwrap();
        for n in [1, 2, 3, 4, 4, 1, 2, 3] {
            probes.observe(ts, ip(n));
        }
        let report = probes.finish(None);
        assert_eq!(report.incomplete_windows, 1);
        assert_eq!(report.untracked_trap_hits, 2);
        assert_eq!(report.signal_windows, 1);
        assert_eq!(report.top_windows[0].trap_hits, 8);
        assert_eq!(report.top_windows[0].observed_sources, 3);
        assert!(!report.top_windows[0].distinct_source_count_complete);
    }

    #[test]
    fn ranking_is_bounded_and_reports_omitted_windows() {
        let mut probes = DistributedProbes::default();
        let ts = timestamp("2026-12-20T00:00:00Z").unwrap();
        for offset in 0..21 {
            for n in [1, 2, 3, 1, 2, 3, 1, 2] {
                probes.observe(ts + time::Duration::minutes(offset * 5), ip(n));
            }
        }
        let report = probes.finish(None);
        assert_eq!(report.signal_windows, 21);
        assert_eq!(report.signal_windows_omitted, 1);
        assert_eq!(report.top_windows.len(), 20);
        assert_eq!(report.top_windows[0].start_utc, "2026-12-20T00:00:00Z");
    }
}
