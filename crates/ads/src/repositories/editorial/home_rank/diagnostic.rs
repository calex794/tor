//! Evidence-only switch and sampled stage timings. Never merge this module.
use std::sync::{
    OnceLock,
    atomic::{AtomicU64, Ordering},
};
use std::time::Instant;

pub(super) const HYDRATE_M2: &str = include_str!("hydrate_m2.sql");
static MODE: OnceLock<Option<&'static str>> = OnceLock::new();
static COUNTS: [AtomicU64; 4] = [
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
    AtomicU64::new(0),
];

fn mode() -> Option<&'static str> {
    *MODE.get_or_init(|| {
        if std::env::var("GITHUB_ACTIONS").as_deref() != Ok("true")
            || std::env::var("GITHUB_EVENT_NAME").as_deref() != Ok("pull_request")
            || std::env::var("GITHUB_REPOSITORY").as_deref() != Ok("calex794/tor")
            || std::env::var("GITHUB_HEAD_REF").as_deref() != Ok("i/tor-home-flow-pool-01")
            || std::env::var("DATABASE_URL").as_deref()
                != Ok("postgresql://tor_app:tor-load-ci-app@127.0.0.1:5432/tor_ci")
            || std::env::var("TOR_CI_HOME_RANK_SUSTAINED").as_deref() != Ok("1")
        {
            return None;
        }
        let selected = match std::env::var("TOR_CI_HOME_HYDRATE_MODE").as_deref() {
            Ok("original") => "original",
            Ok("m2") => "m2",
            _ => return None,
        };
        eprintln!("HOME_M2_SELECTED {selected}");
        Some(selected)
    })
}

pub(super) fn hydrate_sql() -> &'static str {
    if mode() == Some("m2") {
        HYDRATE_M2
    } else {
        super::HYDRATE
    }
}

// Deterministic independent 1/16 sampling per scope and cohort. Drop records
// the active stage even on timeout/cancellation; no reader ID, token or SQL.
pub(super) struct Trace {
    sampled: bool,
    scope: &'static str,
    member: bool,
    stage: &'static str,
    started: Instant,
    durations: Vec<(&'static str, u128)>,
}
impl Trace {
    pub(super) fn new(scope: &'static str, member: bool, stage: &'static str) -> Self {
        let index = usize::from(scope == "read") * 2 + usize::from(member);
        let sampled = mode().is_some()
            && COUNTS[index].fetch_add(1, Ordering::Relaxed) % 16 == 0;
        Self {
            sampled,
            scope,
            member,
            stage,
            started: Instant::now(),
            durations: Vec::new(),
        }
    }

    pub(super) fn step(&mut self, next: &'static str) {
        if self.sampled {
            self.durations.push((self.stage, self.started.elapsed().as_micros()));
            self.stage = next;
            self.started = Instant::now();
        }
    }
}

impl Drop for Trace {
    fn drop(&mut self) {
        if !self.sampled {
            return;
        }
        let cohort = if self.member { "member" } else { "guest" };
        let mut fields = String::new();
        use std::fmt::Write as _;
        for (stage, us) in &self.durations {
            let _ = write!(fields, " {stage}={us}");
        }
        eprintln!(
            "HOME_M2_TRACE {} {} end={} active_us={}{}",
            self.scope,
            cohort,
            self.stage,
            self.started.elapsed().as_micros(),
            fields
        );
    }
}
