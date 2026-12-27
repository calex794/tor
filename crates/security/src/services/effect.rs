use super::{
    intelligence::percent,
    logs::Row,
    window::{add, count, Counts},
};
use serde::Serialize;

#[derive(Default, Serialize)]
pub struct Effect {
    pub with_upstream_evidence: u64,
    pub perimeter_denied_without_upstream: u64,
    pub other_without_upstream: u64,
    pub perimeter_denied_percent: Option<f64>,
    pub upstream_signals: u64,
    pub upstream_signals_by_route: Counts,
    pub upstream_signals_by_status: Counts,
    pub upstream_would_reject: u64,
    pub upstream_scanner_candidates: u64,
    pub upstream_claimed_crawlers: u64,
    pub upstream_claimed_ai_crawlers: u64,
}

impl Effect {
    pub(crate) fn observe(&mut self, row: &Row) {
        let super::logs::Source::Edge {
            class,
            blocked,
            reached,
            ..
        } = &row.source
        else {
            return;
        };
        let denied = *blocked || row.limit == "REJECTED";
        if !*reached {
            if denied {
                add(&mut self.perimeter_denied_without_upstream, 1);
            } else {
                add(&mut self.other_without_upstream, 1);
            }
            return;
        }
        add(&mut self.with_upstream_evidence, 1);
        add(
            &mut self.upstream_claimed_crawlers,
            u64::from(class == "crawler_claimed"),
        );
        add(
            &mut self.upstream_claimed_ai_crawlers,
            u64::from(class == "ai_crawler_claimed"),
        );
        add(
            &mut self.upstream_scanner_candidates,
            u64::from(class == "scanner_candidate"),
        );
        let dry = row.limit == "REJECTED_DRY_RUN";
        add(&mut self.upstream_would_reject, u64::from(dry));
        if denied || dry || matches!(row.status, 403 | 404 | 429 | 444) {
            add(&mut self.upstream_signals, 1);
            count(&mut self.upstream_signals_by_route, &row.route, 1);
            count(
                &mut self.upstream_signals_by_status,
                &row.status.to_string(),
                1,
            );
        }
    }
    pub(crate) fn finish(mut self, requests: u64) -> Self {
        self.perimeter_denied_percent = percent(self.perimeter_denied_without_upstream, requests);
        self
    }
}
