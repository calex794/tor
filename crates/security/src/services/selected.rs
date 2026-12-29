use super::{
    intelligence::{MAX_MINUTE_BUCKETS, SourceProfile},
    logs::{self, Source},
    window::{Summary, Window},
};
use crate::domain::Evidence;
use std::net::IpAddr;

/// One explicit local lookup is independent of the aggregate source cap.
pub struct Selected {
    window: Window,
    ip: IpAddr,
    profile: SourceProfile,
    remaining_minute_buckets: usize,
}
impl Selected {
    pub fn new(window: Window, ip: IpAddr) -> Self {
        Self {
            window,
            ip: ip.to_canonical(),
            profile: SourceProfile::default(),
            remaining_minute_buckets: MAX_MINUTE_BUCKETS,
        }
    }
    pub fn ingest(&mut self, line: &str) {
        let row = logs::security(line);
        if self.window.accept(row.as_ref()).is_none() {
            return;
        }
        if let Some(logs::Row {
            source: Source::Security(ip),
            status,
            route,
            ts,
            ..
        }) = row
            && ip.to_canonical() == self.ip
            && route != "monitoring"
        {
            self.profile.observe(
                status,
                route == "trap",
                ts.unix_timestamp().div_euclid(60),
                &mut self.remaining_minute_buckets,
            );
        }
    }
    pub fn finish(self) -> (Evidence, Summary) {
        (self.profile.evidence, self.window.finish())
    }
}
