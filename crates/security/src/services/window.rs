use super::logs::Row;
use serde::Serialize;
use std::collections::BTreeMap;
use time::{Duration, OffsetDateTime, UtcOffset};

pub type Counts = BTreeMap<String, u64>;
pub(crate) fn add(v: &mut u64, n: u64) {
    *v = v.saturating_add(n);
}
pub(crate) fn count(map: &mut Counts, key: &str, n: u64) {
    if let Some(value) = map.get_mut(key) {
        add(value, n);
    } else {
        map.insert(key.to_owned(), n);
    }
}

fn iso(t: OffsetDateTime) -> String {
    let fraction = if t.microsecond() == 0 {
        String::new()
    } else {
        format!(".{:06}", t.microsecond())
    };
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{fraction}+00:00",
        t.year(),
        t.month() as u8,
        t.day(),
        t.hour(),
        t.minute(),
        t.second()
    )
}

#[derive(Default, Serialize)]
pub(crate) struct Minute {
    minute_utc: String,
    requests: u64,
    http_429: u64,
    http_5xx: u64,
    would_reject: u64,
    rejected: u64,
    #[serde(skip_serializing_if = "is_zero")]
    pub signals: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub forwarded_denials: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scanner_candidates: Option<u64>,
}
fn is_zero(x: &u64) -> bool {
    *x == 0
}

#[derive(Serialize)]
pub struct Coverage {
    examined_lines: u64,
    pub from_utc: String,
    pub to_utc: String,
    pub observed_before_start: bool,
    pub empty_full_minutes_utc: Vec<String>,
    pub input_truncated_by_report: bool,
    pub input_files: usize,
    note: &'static str,
}

#[derive(Serialize)]
pub struct Summary {
    pub minutes: u32,
    pub requests: u64,
    pub invalid_lines: u64,
    pub outside_window: u64,
    pub statuses: Counts,
    pub route_groups: Counts,
    pub limiter_results: Counts,
    pub coverage: Coverage,
    per_minute: Vec<Minute>,
}
impl Summary {
    pub fn peak_rpm(&self) -> u64 {
        self.per_minute
            .iter()
            .map(|m| m.requests)
            .max()
            .unwrap_or(0)
    }

    /// The two logs overlap. Match counts, not identities or completeness.
    pub fn observed_counts_match(&self, other: &Self) -> bool {
        self.coverage.from_utc == other.coverage.from_utc
            && self.coverage.to_utc == other.coverage.to_utc
            && self.requests == other.requests
            && self.statuses == other.statuses
            && self.per_minute.len() == other.per_minute.len()
            && self
                .per_minute
                .iter()
                .zip(&other.per_minute)
                .all(|(a, b)| a.minute_utc == b.minute_utc && a.requests == b.requests)
    }
}
pub struct Window {
    start: OffsetDateTime,
    end: OffsetDateTime,
    exclusive_end: bool,
    minutes: BTreeMap<i64, Minute>,
    summary: Summary,
}
impl Window {
    pub fn new(end: OffsetDateTime, minutes: u32, input_files: usize) -> Option<Self> {
        if !(1..=10080).contains(&minutes) {
            return None;
        }
        let end = end.checked_to_offset(UtcOffset::UTC)?;
        let start = end.checked_sub(Duration::minutes(minutes.into()))?;
        if start.year() < 1 || end.year() > 9999 {
            return None;
        }
        let coverage = Coverage {
            examined_lines: 0,
            from_utc: iso(start),
            to_utc: iso(end),
            observed_before_start: false,
            empty_full_minutes_utc: Vec::new(),
            input_truncated_by_report: false,
            input_files,
            note: "Empty minutes may be idle. Counts cover only the supplied files.",
        };
        Some(Self {
            start,
            end,
            exclusive_end: false,
            minutes: BTreeMap::new(),
            summary: Summary {
                minutes,
                requests: 0,
                invalid_lines: 0,
                outside_window: 0,
                statuses: Counts::new(),
                route_groups: Counts::new(),
                limiter_results: Counts::new(),
                coverage,
                per_minute: Vec::new(),
            },
        })
    }
    /// Historical calendar buckets are half-open [start, end).
    /// Legacy and rolling reports keep their inclusive end.
    pub fn with_exclusive_end(mut self) -> Self {
        self.exclusive_end = true;
        self
    }

    pub(crate) fn accept(&mut self, row: Option<&Row>) -> Option<&mut Minute> {
        let s = &mut self.summary;
        add(&mut s.coverage.examined_lines, 1);
        let Some(row) = row else {
            add(&mut s.invalid_lines, 1);
            return None;
        };
        if row.ts < self.start || row.ts > self.end || (self.exclusive_end && row.ts == self.end) {
            add(&mut s.outside_window, 1);
            s.coverage.observed_before_start |= row.ts < self.start;
            return None;
        }
        add(&mut s.requests, 1);
        count(&mut s.statuses, &row.status.to_string(), 1);
        count(&mut s.route_groups, &row.route, 1);
        count(
            &mut s.limiter_results,
            if row.limit.is_empty() {
                "-"
            } else {
                &row.limit
            },
            1,
        );
        let key = row.ts.unix_timestamp().div_euclid(60);
        let m =
            self.minutes.entry(key).or_insert_with(|| Minute {
                minute_utc: iso(
                    OffsetDateTime::from_unix_timestamp(key * 60).expect("minute in range")
                ),
                ..Minute::default()
            });
        add(&mut m.requests, 1);
        add(&mut m.http_429, u64::from(row.status == 429));
        add(&mut m.http_5xx, u64::from(row.status >= 500));
        add(
            &mut m.would_reject,
            u64::from(row.limit == "REJECTED_DRY_RUN"),
        );
        add(&mut m.rejected, u64::from(row.limit == "REJECTED"));
        Some(m)
    }
    pub fn finish(mut self) -> Summary {
        let start = self.start.unix_timestamp().div_euclid(60)
            + i64::from(self.start.second() != 0 || self.start.nanosecond() != 0);
        let end = self.end.unix_timestamp().div_euclid(60);
        for minute in start..end {
            if !self.minutes.contains_key(&minute) {
                let t = OffsetDateTime::from_unix_timestamp(minute * 60).expect("minute in range");
                self.summary.coverage.empty_full_minutes_utc.push(iso(t));
            }
        }
        self.summary.per_minute = self.minutes.into_values().collect();
        self.summary
    }
}

#[derive(Default)]
pub struct Latency {
    values: BTreeMap<u64, u64>,
    samples: u64,
    max_ms: u64,
    overflow: bool,
}
#[derive(Serialize)]
pub struct Timing {
    samples: u64,
    pub max_ms: u64,
    pub p95_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    p95_unavailable: Option<&'static str>,
}

impl Latency {
    pub fn record(&mut self, ms: u64) {
        add(&mut self.samples, 1);
        self.max_ms = self.max_ms.max(ms);
        if self.values.len() < 4096 || self.values.contains_key(&ms) {
            add(self.values.entry(ms).or_default(), 1);
        } else {
            self.overflow = true;
        }
    }
    pub fn finish(self) -> Option<Timing> {
        if self.samples == 0 {
            return None;
        }
        let mut target = self.samples - self.samples / 20;
        let p95_ms = if self.overflow {
            None
        } else {
            self.values.into_iter().find_map(|(ms, hits)| {
                target = target.saturating_sub(hits);
                (target == 0).then_some(ms)
            })
        };
        Some(Timing {
            samples: self.samples,
            max_ms: self.max_ms,
            p95_ms,
            p95_unavailable: self.overflow.then_some("distinct_value_limit"),
        })
    }
}
