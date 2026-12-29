use super::effect::Effect;
use super::logs::{self, Source};
use super::window::{add, count, Counts, Latency, Summary, Timing, Window};
use serde::Serialize;
use std::collections::BTreeMap;
use std::net::IpAddr;

const MAX_SIGNALS: usize = 4096;

pub struct Security {
    window: Window,
    full: bool,
    candidates: Counts,
    untracked: u64,
}

fn label(ip: IpAddr, full: bool) -> String {
    match (ip, full) {
        (IpAddr::V4(v), false) => format!(
            "{}/24",
            std::net::Ipv4Addr::from(u32::from(v) & (!0u32 << 8))
        ),
        (IpAddr::V6(v), false) => format!(
            "{}/64",
            std::net::Ipv6Addr::from(u128::from(v) & (!0u128 << 64))
        ),
        _ => ip.to_string(),
    }
}
#[derive(Serialize)]
pub struct Candidate {
    source: String,
    signals: u64,
}
#[derive(Serialize)]
pub struct Legacy {
    schema: &'static str,
    #[serde(flatten)]
    pub summary: Summary,
    candidate_sources: Vec<Candidate>,
    outside_window_or_invalid_lines: u64,
    untracked_source_signals: u64,
    candidate_ranking_complete: bool,
    note: &'static str,
    privacy: &'static str,
}

impl Security {
    pub fn new(window: Window, full: bool) -> Self {
        Self {
            window,
            full,
            candidates: Counts::new(),
            untracked: 0,
        }
    }
    pub fn ingest(&mut self, line: &str) {
        let row = logs::security(line);
        let Some(m) = self.window.accept(row.as_ref()) else {
            return;
        };
        let Some(row) = row else {
            return;
        };
        let Source::Security(ip) = row.source else {
            return;
        };
        if row.route == "monitoring" {
            return;
        }
        if matches!(row.status, 403 | 404 | 429 | 444)
            || row.route == "trap"
            || row.limit.contains("REJECTED")
        {
            add(&mut m.signals, 1);
            let key = label(ip, self.full);
            if self.candidates.len() < MAX_SIGNALS || self.candidates.contains_key(&key) {
                count(&mut self.candidates, &key, 1);
            } else {
                add(&mut self.untracked, 1);
            }
        }
    }
    pub fn finish(self) -> Legacy {
        let summary = self.window.finish();
        let outside_window_or_invalid_lines =
            summary.invalid_lines.saturating_add(summary.outside_window);
        let mut sources: Vec<_> = self
            .candidates
            .into_iter()
            .map(|(source, signals)| Candidate { source, signals })
            .collect();
        sources.sort_by(|a, b| b.signals.cmp(&a.signals).then(a.source.cmp(&b.source)));
        sources.truncate(10);
        Legacy {
            schema: "tor.nginx_security_window.v1",
            summary,
            candidate_sources: sources,
            outside_window_or_invalid_lines,
            untracked_source_signals: self.untracked,
            candidate_ranking_complete: self.untracked == 0,
            note: "Signals are requests, not unique bots or proof of an attack.",
            privacy: "Exact IPs shown only on explicit --show-full-ip.",
        }
    }
}

#[derive(Default, Serialize)]
pub struct Class {
    pub requests: u64,
    bytes: u128,
    http_5xx: u64,
    would_reject: u64,
    rejected: u64,
    pub upstream: u64,
    request_time: Option<Timing>,
    upstream_time: Option<Timing>,
}
#[derive(Default)]
struct Sample {
    counters: Class,
    request: Latency,
    upstream: Latency,
}
#[derive(Serialize)]
pub struct EdgeReport {
    schema: &'static str,
    #[serde(flatten)]
    pub summary: Summary,
    pub forwarded_denials: u64,
    pub classes: BTreeMap<String, Class>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effectiveness: Option<Effect>,
}
pub struct Edge {
    window: Window,
    forwarded: u64,
    samples: BTreeMap<String, Sample>,
    effect: Option<Effect>,
}
impl Edge {
    pub fn new(window: Window) -> Self {
        Self {
            window,
            forwarded: 0,
            samples: BTreeMap::new(),
            effect: None,
        }
    }
    pub fn with_effect(mut self) -> Self {
        self.effect = Some(Effect::default());
        self
    }
    pub fn ingest(&mut self, line: &str) {
        let row = logs::edge(line);
        let Some(m) = self.window.accept(row.as_ref()) else {
            return;
        };
        let Some(row) = row else {
            return;
        };
        if let Some(effect) = &mut self.effect {
            effect.observe(&row);
        }
        let Source::Edge {
            class,
            blocked,
            reached,
            upstream_ms,
            bytes,
        } = row.source
        else {
            return;
        };
        let forwarded = u64::from(blocked && reached);
        add(&mut self.forwarded, forwarded);
        add(m.forwarded_denials.get_or_insert(0), forwarded);
        add(
            m.scanner_candidates.get_or_insert(0),
            u64::from(class == "scanner_candidate"),
        );
        let sample = self.samples.entry(class).or_default();
        let c = &mut sample.counters;
        add(&mut c.requests, 1);
        c.bytes = c.bytes.saturating_add(bytes.into());
        add(&mut c.http_5xx, u64::from(row.status >= 500));
        add(
            &mut c.would_reject,
            u64::from(row.limit == "REJECTED_DRY_RUN"),
        );
        add(&mut c.rejected, u64::from(row.limit == "REJECTED"));
        add(&mut c.upstream, u64::from(reached));
        sample.request.record(row.ms);
        if let Some(ms) = upstream_ms {
            sample.upstream.record(ms);
        }
    }
    pub fn finish(self) -> EdgeReport {
        let classes = self
            .samples
            .into_iter()
            .map(|(k, s)| {
                (
                    k,
                    Class {
                        request_time: s.request.finish(),
                        upstream_time: s.upstream.finish(),
                        ..s.counters
                    },
                )
            })
            .collect();
        let summary = self.window.finish();
        let schema = if self.effect.is_some() {
            "tor.edge_report.v2"
        } else {
            "tor.edge_window.v1"
        };
        let effectiveness = self.effect.map(|e| e.finish(summary.requests));
        EdgeReport {
            schema,
            summary,
            effectiveness,
            forwarded_denials: self.forwarded,
            classes,
        }
    }
}
