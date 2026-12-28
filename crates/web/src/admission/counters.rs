//! Fixed vocabularies only. No cookie, IP, URL, session or account labels.
use super::Mode;
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    fmt::Write,
    sync::atomic::{AtomicBool, AtomicU64, Ordering},
    time::{Duration, Instant},
};
use tor_accounts::services::admission::{Refusal, Reputation};

const LEVELS: [&str; 4] = ["unknown", "confirmed", "familiar", "changed_network"];
const OUTCOMES: [&str; 5] = [
    "admit",
    "would_limit_account",
    "would_limit_capacity",
    "limit_account",
    "limit_capacity",
];
static TOTALS: [[AtomicU64; 5]; 4] = [const { [const { AtomicU64::new(0) }; 5] }; 4];
static OBSERVING: AtomicBool = AtomicBool::new(false);

pub(super) fn set_startup_mode(mode: Mode) {
    OBSERVING.store(mode == Mode::Observe, Ordering::Relaxed);
}

type Snapshot = [[u64; 5]; 4];

fn snapshot() -> Snapshot {
    std::array::from_fn(|r| {
        let row = &TOTALS[r];
        std::array::from_fn(|i| row[i].load(Ordering::Relaxed))
    })
}

fn summary(counts: [u64; 5]) -> Value {
    let requests = counts.into_iter().fold(0_u64, u64::saturating_add);
    let limited = counts[1].saturating_add(counts[2]);
    let percent = (requests > 0).then(|| 100.0 * limited as f64 / requests as f64);
    json!({
        "requests": requests,
        "would_limit_account": counts[1],
        "would_limit_capacity": counts[2],
        "would_limit_percent": percent,
        "refused": counts[3].saturating_add(counts[4]),
    })
}

fn window(before: Snapshot, after: Snapshot, intervals: usize, duration: Duration) -> Value {
    let mut total = [0_u64; 5];
    let mut levels = json!({});
    for (row, name) in LEVELS.iter().enumerate() {
        let delta = std::array::from_fn(|i| after[row][i].saturating_sub(before[row][i]));
        for (sum, n) in total.iter_mut().zip(delta) {
            *sum = sum.saturating_add(n);
        }
        levels[*name] = summary(delta);
    }
    json!({
        "mode": "observe",
        "seconds": duration.as_secs(),
        "intervals": intervals,
        "total": summary(total),
        "levels": levels,
    })
}

fn roll(
    history: &mut VecDeque<(Instant, Snapshot)>,
    now: Instant,
    current: Snapshot,
) -> Option<Value> {
    let report = history.front().map(|&(start, before)| {
        let elapsed = now.duration_since(start);
        window(before, current, history.len(), elapsed)
    });
    if history.len() >= 15 {
        history.pop_front();
    }
    history.push_back((now, current));
    report
}

// Only aggregate counts go to the local service journal. No per-request I/O.
pub(super) async fn report_windows() {
    let mut history = VecDeque::from([(Instant::now(), snapshot())]);
    loop {
        tokio::time::sleep(Duration::from_secs(60)).await;
        if let Some(report) = roll(&mut history, Instant::now(), snapshot()) {
            eprintln!("TOR_ADMISSION {report}");
        }
    }
}

pub(super) fn record(level: Reputation, reason: Option<Refusal>, mode: Mode) {
    let row = match level {
        Reputation::Unknown => 0,
        Reputation::Confirmed => 1,
        Reputation::Familiar => 2,
        Reputation::ChangedNetwork => 3,
    };
    let column = match (reason, mode) {
        (None, _) => 0,
        (Some(Refusal::Account), Mode::Observe) => 1,
        (Some(Refusal::Capacity), Mode::Observe) => 2,
        (Some(Refusal::Account), _) => 3,
        (Some(Refusal::Capacity), _) => 4,
    };
    TOTALS[row][column].fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn append_metrics(text: &mut String) {
    let observing = u8::from(OBSERVING.load(Ordering::Relaxed));
    text.push_str("# TYPE tor_admission_observe gauge\n");
    writeln!(text, "tor_admission_observe {observing}").expect("String");
    text.push_str("# HELP tor_admission_total Local scheduling decisions before session lookup.\n");
    text.push_str("# TYPE tor_admission_total counter\n");
    for (row, level) in LEVELS.iter().enumerate() {
        for (column, outcome) in OUTCOMES.iter().enumerate() {
            let count = TOTALS[row][column].load(Ordering::Relaxed);
            writeln!(
                text,
                "tor_admission_total{{level=\"{level}\",outcome=\"{outcome}\"}} {count}"
            )
            .expect("String");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn report_counts_only_the_sample_and_distinguishes_empty_levels() {
        let mut before = [[0; 5]; 4];
        before[2] = [11, 1, 0, 0, 0];
        let mut after = before;
        after[2] = [1000, 10, 2, 0, 0];
        let report = window(before, after, 15, Duration::from_secs(900));
        assert_eq!(report["total"]["requests"], 1000);
        assert_eq!(report["total"]["would_limit_account"], 9);
        assert_eq!(report["total"]["would_limit_capacity"], 2);
        assert_eq!(report["total"]["would_limit_percent"], 1.1);
        assert_eq!(report["total"]["refused"], 0);
        assert_eq!(report["levels"]["familiar"], report["total"]);
        assert!(report["levels"]["unknown"]["would_limit_percent"].is_null());
    }

    #[test]
    fn journal_rolls_at_fifteen_intervals_and_restarts_cold() {
        let mut history = VecDeque::new();
        let start = Instant::now();
        let mut counts = [[0; 5]; 4];
        assert!(roll(&mut history, start, counts).is_none());
        for minute in 1..=31 {
            counts[0][0] = minute;
            let now = start + Duration::from_secs(minute * 60);
            let report = roll(&mut history, now, counts).unwrap();
            assert_eq!(report["total"]["requests"], minute.min(15));
            assert_eq!(report["seconds"], minute.min(15) * 60);
            assert_eq!(report["intervals"], minute.min(15));
            assert!(history.len() <= 15);
        }
        assert!(roll(&mut VecDeque::new(), Instant::now(), counts).is_none());
    }
}
