//! Fixed vocabularies only. No cookie, IP, URL, session or account labels.
use super::Mode;
use std::{
    fmt::Write,
    sync::atomic::{AtomicU64, Ordering},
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
