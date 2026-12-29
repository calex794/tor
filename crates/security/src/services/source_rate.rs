//! Bounded, order-independent source minute counters.
use super::window::add;
use crate::domain::Evidence;
use serde::Serialize;
use std::collections::BTreeMap;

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

#[cfg(test)]
mod tests {
    use super::*;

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
}
