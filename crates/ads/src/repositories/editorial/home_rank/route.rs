//! Isolated CI evidence for exceptional ranked paths, including cancelled SQL.
use std::sync::OnceLock;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

static ENABLED: OnceLock<bool> = OnceLock::new();

pub(in super::super) struct Attempt {
    started: Option<Instant>,
    route: &'static str,
    outcome: &'static str,
}

impl Attempt {
    pub(in super::super) fn new(route: &'static str) -> Self {
        let enabled = *ENABLED.get_or_init(|| {
            std::env::var("GITHUB_ACTIONS").as_deref() == Ok("true")
                && std::env::var("TOR_CI_PERF02_POOL_TIMING").as_deref() == Ok("1")
        });
        Self {
            started: enabled.then(Instant::now),
            route,
            outcome: "cancelled",
        }
    }

    pub(in super::super) fn finish(mut self, outcome: &'static str) {
        self.outcome = outcome;
    }
}

impl Drop for Attempt {
    fn drop(&mut self) {
        let Some(started) = self.started else {
            return;
        };
        let epoch_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        eprintln!(
            "TOR_HOME_ROUTE_SAMPLE epoch_ms={epoch_ms} route={} outcome={} elapsed_us={}",
            self.route,
            self.outcome,
            started.elapsed().as_micros(),
        );
    }
}
