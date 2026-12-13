//! Isolated homepage timing: fixed phase names and numeric totals only.
use std::{
    future::Future,
    sync::{Arc, Mutex},
    time::Instant,
};

#[derive(Clone, Copy)]
#[repr(usize)]
pub(crate) enum Phase {
    Latest,
    Releases,
    Rising,
    PublicCovers,
    PublicRender,
    Session,
    Mixed,
    MixedCovers,
    MixedCdn,
    Fallback,
    RecActor,
    RecFeed,
    Navigation,
    Renewal,
    Other,
}

const NAMES: [&str; 15] = [
    "latest",
    "releases",
    "rising",
    "public_covers",
    "public_render",
    "session",
    "mixed",
    "mixed_covers",
    "mixed_cdn",
    "fallback",
    "rec_actor",
    "rec_feed",
    "navigation",
    "renewal",
    "other",
];

#[derive(Clone, Copy, Default)]
struct Totals {
    visits: u64,
    wall_us: u64,
    queries: u64,
    query_us: u64,
    acquires: u64,
    acquire_us: u64,
}

type Report = Arc<Mutex<[Totals; NAMES.len()]>>;

tokio::task_local! {
    static REPORT: Report;
    static PHASE: Phase;
}

struct Visit {
    report: Report,
    phase: Phase,
    started: Instant,
}

impl Drop for Visit {
    fn drop(&mut self) {
        let mut report = self
            .report
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let row = &mut report[self.phase as usize];
        row.visits += 1;
        row.wall_us = row
            .wall_us
            .saturating_add(u64::try_from(self.started.elapsed().as_micros()).unwrap_or(u64::MAX));
    }
}

pub(crate) async fn phase<F: Future>(phase: Phase, future: F) -> F::Output {
    let Ok(report) = REPORT.try_with(Arc::clone) else {
        return future.await;
    };
    // Drop also records time spent in a future cancelled by the outer deadline.
    let _visit = Visit {
        report,
        phase,
        started: Instant::now(),
    };
    PHASE.scope(phase, future).await
}

pub(super) fn query(us: u64) {
    record(|row| {
        row.queries = row.queries.saturating_add(1);
        row.query_us = row.query_us.saturating_add(us);
    });
}

pub(super) fn acquire(us: u64) {
    record(|row| {
        row.acquires = row.acquires.saturating_add(1);
        row.acquire_us = row.acquire_us.saturating_add(us);
    });
}

fn record(update: impl FnOnce(&mut Totals)) {
    let _ = REPORT.try_with(|report| {
        let phase = PHASE.try_with(|phase| *phase).unwrap_or(Phase::Other);
        let mut report = report
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        update(&mut report[phase as usize]);
    });
}

pub(super) async fn observe<F: Future>(future: F, enabled: bool) -> (F::Output, Option<String>) {
    if !enabled {
        return (future.await, None);
    }
    let report = Arc::new(Mutex::new([Totals::default(); NAMES.len()]));
    let output = REPORT.scope(report.clone(), future).await;
    let report = report
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let header = NAMES
        .iter()
        .zip(report.iter())
        .map(|(name, row)| {
            format!(
                "{name}={},{},{},{},{},{}",
                row.visits, row.wall_us, row.queries, row.query_us, row.acquires, row.acquire_us
            )
        })
        .collect::<Vec<_>>()
        .join(";");
    (output, Some(header))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn concurrent_reports_do_not_mix_and_cancelled_phases_are_counted() {
        let (((), first), ((), second)) = tokio::join!(
            observe(
                async {
                    phase(Phase::Latest, async {
                        query(11);
                        acquire(7);
                    })
                    .await;
                    let result = tokio::time::timeout(
                        std::time::Duration::from_millis(1),
                        phase(Phase::Mixed, std::future::pending::<()>()),
                    )
                    .await;
                    assert!(result.is_err());
                },
                true
            ),
            observe(
                async {
                    phase(Phase::Session, async {
                        query(29);
                    })
                    .await;
                    query(5);
                },
                true
            ),
        );
        let first = first.unwrap();
        let second = second.unwrap();
        assert!(first
            .split(';')
            .any(|row| row.starts_with("latest=1,") && row.ends_with(",1,11,1,7")));
        assert!(first.contains("mixed=1,"));
        assert!(second.contains("latest=0,0,0,0,0,0"));
        assert!(second.contains("other=0,0,1,5,0,0"));
    }
}
