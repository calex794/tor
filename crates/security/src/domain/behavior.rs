use serde::Serialize;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Activity {
    Reader,
    Crawler,
    Scanner,
    Automation,
    #[default]
    Unknown,
}

/// One source during one window. Verified flags are for trusted callers only.
/// No country, ASN, user agent, route name or address confers trust.
#[derive(Clone, Copy, Debug, Default, Serialize)]
pub struct Evidence {
    pub requests: u64,
    pub http_404: u64,
    pub probes: u64,
    pub unique_paths: Option<u64>,
    pub peak_rpm: Option<u64>,
    pub automation_hints: u64,
    pub verified_reader: bool,
    pub verified_crawler: bool,
}

impl Evidence {
    pub fn classify(&self) -> Activity {
        use Activity::*;
        if self.requests == 0 {
            return Unknown;
        }
        // Deliberately conservative heuristics, never a blocking decision.
        let repeated_traps = self.probes >= 8 && self.probes >= self.requests.div_ceil(4);
        let broad_sweep = self.unique_paths.is_some_and(|x| x >= 40)
            && self.peak_rpm.is_some_and(|x| x >= 30)
            && self.http_404 >= self.requests - self.requests / 10;
        if repeated_traps || broad_sweep {
            return Scanner;
        }
        match (self.verified_reader, self.verified_crawler) {
            (true, false) => Reader,
            (false, true) => Crawler,
            (false, false)
                if self.automation_hints >= 10
                    && self.automation_hints >= self.requests.div_ceil(2) =>
            {
                Automation
            }
            _ => Unknown,
        }
    }

    pub fn observe(&mut self, status: u16, trap: bool) {
        self.requests = self.requests.saturating_add(1);
        self.http_404 = self.http_404.saturating_add(u64::from(status == 404));
        self.probes = self.probes.saturating_add(u64::from(trap));
    }
}
