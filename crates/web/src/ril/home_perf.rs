//! CI-only sampled, request-local timing for the HOME shelf.
//! Fixed stage/outcome vocabulary; never log SQL, URLs, sessions or book IDs.
use std::{cell::RefCell, fmt::Write as _, future::Future, time::Instant};

use super::sqlx_observer::SqlxMeasurement;

const MAX_PHASES: usize = 24;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stage {
    Policy,
    LiveHint,
    Viewer,
    Interests,
    Cards,
    Priority,
    Featured,
    Completion,
    Render,
}

impl Stage {
    fn label(self) -> &'static str {
        match self {
            Self::Policy => "policy",
            Self::LiveHint => "live_hint",
            Self::Viewer => "viewer",
            Self::Interests => "interests",
            Self::Cards => "cards",
            Self::Priority => "priority",
            Self::Featured => "featured",
            Self::Completion => "completion",
            Self::Render => "render",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    Ok,
    Empty,
    Unavailable,
    Timeout,
    Cancelled,
    Skipped,
}

impl Outcome {
    fn label(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Empty => "empty",
            Self::Unavailable => "unavailable",
            Self::Timeout => "timeout",
            Self::Cancelled => "cancelled",
            Self::Skipped => "skipped",
        }
    }
}

#[derive(Debug)]
struct Sample {
    stage: Stage,
    outcome: Outcome,
    elapsed_us: u128,
}

#[derive(Default)]
pub(super) struct Report {
    samples: Vec<Sample>,
    overflow: usize,
}

tokio::task_local! {
    static REPORT: RefCell<Report>;
}

pub(super) async fn observe<F: Future>(
    future: F,
    sampled: bool,
) -> (F::Output, Option<Report>) {
    if !sampled {
        return (future.await, None);
    }
    REPORT
        .scope(RefCell::new(Report::default()), async {
            let output = future.await;
            let report = REPORT.with(|report| std::mem::take(&mut *report.borrow_mut()));
            (output, Some(report))
        })
        .await
}

// Dropping an unfinished phase (including cancellation by an enclosing
// timeout) records it as cancelled, not as a successful zero-duration call.
pub(crate) struct Span {
    stage: Stage,
    started: Option<Instant>,
    outcome: Outcome,
}

pub(crate) fn span(stage: Stage) -> Span {
    Span {
        stage,
        started: REPORT.try_with(|_| Instant::now()).ok(),
        outcome: Outcome::Cancelled,
    }
}

impl Span {
    pub(crate) fn finish(mut self, outcome: Outcome) {
        self.outcome = outcome;
    }
}

impl Drop for Span {
    fn drop(&mut self) {
        if let Some(started) = self.started {
            let _ = REPORT.try_with(|report| {
                let mut report = report.borrow_mut();
                if report.samples.len() < MAX_PHASES {
                    report.samples.push(Sample {
                        stage: self.stage,
                        outcome: self.outcome,
                        elapsed_us: started.elapsed().as_micros(),
                    });
                } else {
                    report.overflow += 1;
                }
            });
        }
    }
}

pub(super) fn emit(
    report: Report,
    epoch_ms: u128,
    status: u16,
    http_us: u128,
    measured: Option<&SqlxMeasurement>,
) {
    if let Some(measured) = measured {
        eprintln!(
            concat!(
                "TOR_HOME_POOL_SAMPLE epoch_ms={} status={} http_us={} ",
                "queries={} acquires={} acquire_total_us={} acquire_max_us={}"
            ),
            epoch_ms,
            status,
            http_us,
            measured.queries,
            measured.pool_acquires,
            measured.pool_acquire_elapsed_us,
            measured.pool_acquire_max_us,
        );
    }
    let mut phases = String::new();
    for sample in report.samples {
        if !phases.is_empty() {
            phases.push(',');
        }
        write!(
            phases,
            "{}:{}:{}",
            sample.stage.label(),
            sample.outcome.label(),
            sample.elapsed_us,
        )
        .expect("String");
    }
    eprintln!(
        "TOR_HOME_PHASE_SAMPLE epoch_ms={epoch_ms} status={status} overflow={} phases={phases}",
        report.overflow,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn home_phase_scope_records_cancellation_and_caps_records() {
        let (_, report) = observe(
            async {
                span(Stage::Viewer).finish(Outcome::Ok);
                drop(span(Stage::Cards));
                for _ in 0..30 {
                    span(Stage::Policy).finish(Outcome::Empty);
                }
            },
            true,
        )
        .await;
        let report = report.unwrap();
        assert_eq!(report.samples.len(), MAX_PHASES);
        assert_eq!(report.overflow, 8);
        assert_eq!(report.samples[0].stage, Stage::Viewer);
        assert_eq!(report.samples[0].outcome, Outcome::Ok);
        assert_eq!(report.samples[1].outcome, Outcome::Cancelled);
        let (_, absent) = observe(
            async { span(Stage::Cards).finish(Outcome::Unavailable) },
            false,
        )
        .await;
        assert!(absent.is_none());
    }

    #[tokio::test]
    async fn concurrent_home_phase_scopes_are_independent() {
        let ((_, a), (_, b)) = tokio::join!(
            observe(
                async {
                    let phase = span(Stage::Priority);
                    tokio::task::yield_now().await;
                    phase.finish(Outcome::Timeout);
                },
                true,
            ),
            observe(
                async {
                    span(Stage::Featured).finish(Outcome::Skipped);
                },
                true,
            ),
        );
        let a = a.unwrap();
        let b = b.unwrap();
        assert_eq!(a.samples.len(), 1);
        assert_eq!(b.samples.len(), 1);
        assert_eq!(a.samples[0].stage, Stage::Priority);
        assert_eq!(a.samples[0].outcome, Outcome::Timeout);
        assert_eq!(b.samples[0].stage, Stage::Featured);
    }
}
