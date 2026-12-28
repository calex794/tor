//! Numeric-only refresh evidence, enabled only by the existing isolated CI flag.
use std::sync::OnceLock;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

static ENABLED: OnceLock<bool> = OnceLock::new();

pub(super) struct Timing {
    started: Option<Instant>,
    checkpoint: Option<Instant>,
    stage: &'static str,
    route: &'static str,
    rows: usize,
    elapsed: [u128; 5],
    success: bool,
}

impl Timing {
    pub(super) fn new() -> Self {
        let enabled = *ENABLED.get_or_init(|| {
            std::env::var("GITHUB_ACTIONS").as_deref() == Ok("true")
                && std::env::var("TOR_CI_PERF02_POOL_TIMING").as_deref() == Ok("1")
        });
        let started = enabled.then(Instant::now);
        Self {
            started,
            checkpoint: started,
            stage: "checkout",
            route: "unknown",
            rows: 0,
            elapsed: [0; 5],
            success: false,
        }
    }

    fn advance(&mut self, index: usize, stage: &'static str) {
        if let Some(last) = self.checkpoint {
            let now = Instant::now();
            self.elapsed[index] = now.duration_since(last).as_micros();
            self.checkpoint = Some(now);
        }
        self.stage = stage;
    }

    pub(super) fn checked_out(&mut self) {
        self.advance(0, "setup");
    }

    pub(super) fn configured(&mut self) {
        self.advance(1, "capture");
    }

    pub(super) fn captured(&mut self, route: &'static str, rows: usize) {
        self.route = route;
        self.rows = rows;
        self.advance(2, "commit");
    }

    pub(super) fn committed(&mut self) {
        self.advance(3, "build");
    }

    pub(super) fn built(&mut self, success: bool) {
        self.success = success;
        self.advance(4, "done");
    }
}

impl Drop for Timing {
    fn drop(&mut self) {
        let Some(started) = self.started else {
            return;
        };
        let epoch_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        eprintln!(
            concat!(
                "TOR_HOME_REFRESH_SAMPLE epoch_ms={} route={} rows={} stage={} success={} ",
                "checkout_us={} setup_us={} capture_us={} commit_us={} build_us={} total_us={}"
            ),
            epoch_ms,
            self.route,
            self.rows,
            self.stage,
            self.success,
            self.elapsed[0],
            self.elapsed[1],
            self.elapsed[2],
            self.elapsed[3],
            self.elapsed[4],
            started.elapsed().as_micros(),
        );
    }
}
