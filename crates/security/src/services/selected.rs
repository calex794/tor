use super::{
    logs::{self, Source},
    window::{Summary, Window},
};
use crate::domain::Evidence;
use std::net::IpAddr;

/// One explicit local lookup is independent of the aggregate source cap.
pub struct Selected {
    window: Window,
    ip: IpAddr,
    evidence: Evidence,
}
impl Selected {
    pub fn new(window: Window, ip: IpAddr) -> Self {
        Self {
            window,
            ip: ip.to_canonical(),
            evidence: Evidence::default(),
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
            ..
        }) = row
            && ip.to_canonical() == self.ip
            && route != "monitoring"
        {
            self.evidence.observe(status, route == "trap");
        }
    }
    pub fn finish(self) -> (Evidence, Summary) {
        (self.evidence, self.window.finish())
    }
}
