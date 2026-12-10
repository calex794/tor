//! Never block HTTP on analytics. A single bounded worker drains compact events.
//! Full/disconnected queues count dropped telemetry, not failed user requests.
mod flow_health;
use crate::domain::{
    BehaviorEvent, BehaviorSketch, FlowPageview, FlowVisitWindows, PathReport, RollupDelta,
    SketchSnapshot, SqlCostEvent, VerifiedSubjectKey, MAX_SUBJECTS,
};
use crate::services::paths_worker::PathRecorder;
use flow_health::{FlowGate, FlowGuard};
use std::collections::{HashSet, VecDeque};
use std::{
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::{self, SyncSender, TrySendError},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

const MAX_QUEUE: usize = 4_096;
enum Message {
    Event(BehaviorEvent, Option<FlowPageview>, Option<i64>),
    Sql(SqlCostEvent),
    Snapshot(mpsc::Sender<SketchSnapshot>),
    Drain(mpsc::Sender<RollupDelta>),
    DrainAsync(tokio::sync::oneshot::Sender<RollupDelta>),
    #[cfg(test)]
    Pause(mpsc::Sender<()>, mpsc::Receiver<()>),
    Forget(VerifiedSubjectKey, mpsc::Sender<bool>),
}

/// Cloneable, request-safe telemetry sender. No raw path or identity fields.
#[derive(Clone)]
pub struct TrafficRecorder {
    sender: SyncSender<Message>,
    dropped: Arc<AtomicU64>,
    flow_candidates: Arc<AtomicU64>,
    flow_dropped: Arc<AtomicU64>,
    flow_gate: Arc<FlowGate>,
    paths: PathRecorder,
    started: Instant,
}

impl TrafficRecorder {
    pub fn start(max_subjects: usize, queue_capacity: usize) -> Self {
        let (sender, receiver) = mpsc::sync_channel(queue_capacity.clamp(1, MAX_QUEUE));
        let dropped = Arc::new(AtomicU64::new(0));
        let paths = PathRecorder::start(max_subjects, queue_capacity);
        let path_sink = paths.clone();
        // Thread creation failure only disables best-effort telemetry.
        let _ = thread::Builder::new()
            .name("tor-ril-traffic".to_owned())
            .spawn(move || {
                let mut sketch = BehaviorSketch::new(max_subjects);
                let mut visits = FlowVisitWindows::new(max_subjects);
                let mut rollup = RollupDelta::default();
                let mut revoked = HashSet::<VerifiedSubjectKey>::new();
                let mut expirations = VecDeque::<(Instant, VerifiedSubjectKey)>::new();
                let mut fail_closed = false;
                loop {
                    let received = receiver.recv();
                    let Ok(message) = received else {
                        break;
                    };
                    match message {
                        Message::Event(mut event, flow, observed_hour) => {
                            // An in-flight request may arrive after consent has
                            // been revoked. It cannot recreate the old path.
                            while let Some((time, key)) = expirations.front().copied() {
                                if time.elapsed() < Duration::from_secs(30 * 60) {
                                    break;
                                }
                                expirations.pop_front();
                                revoked.remove(&key);
                            }
                            if event
                                .subject
                                .is_some_and(|key| fail_closed || revoked.contains(&key))
                            {
                                event.subject = None;
                            }
                            let transition = sketch.record(event);
                            rollup.record(event, transition);
                            if let Some(pageview) = flow {
                                let started = event
                                    .subject
                                    .is_some_and(|key| visits.observe(key, event.at_millis));
                                rollup.record_flow(pageview, event.subject.is_some(), started);
                                rollup.record_observed_flow(pageview, observed_hour);
                            }
                            if event.subject.is_some() {
                                let _ = path_sink.try_record(event);
                            }
                        }
                        Message::Sql(event) => rollup.record_sql(event),
                        Message::Snapshot(reply) => {
                            let _ = reply.send(sketch.snapshot());
                        }
                        Message::Drain(reply) => {
                            let batch = std::mem::take(&mut rollup);
                            let _ = reply.send(batch);
                        }
                        Message::DrainAsync(reply) => {
                            let batch = std::mem::take(&mut rollup);
                            if let Err(batch) = reply.send(batch) {
                                // No other FIFO message ran between take/send.
                                // A cancelled receiver must not consume the data.
                                rollup = batch;
                            }
                        }
                        #[cfg(test)]
                        Message::Pause(ready, resume) => {
                            let _ = ready.send(());
                            let _ = resume.recv();
                        }
                        Message::Forget(key, reply) => {
                            if revoked.insert(key) {
                                if revoked.len() > MAX_SUBJECTS {
                                    // Never sacrifice privacy to reduce memory.
                                    // Disable identified collection until restart.
                                    fail_closed = true;
                                    revoked.clear();
                                    expirations.clear();
                                } else {
                                    expirations.push_back((Instant::now(), key));
                                }
                            }
                            sketch.forget_subject(key);
                            visits.forget(key);
                            // This sends behind all previously submitted path
                            // events; the reply confirms their deletion.
                            let deleted = path_sink.forget_for_privacy(key).is_some();
                            let _ = reply.send(deleted);
                        }
                    }
                }
            });
        Self {
            sender,
            dropped,
            flow_candidates: Arc::new(AtomicU64::new(0)),
            flow_dropped: Arc::new(AtomicU64::new(0)),
            flow_gate: Arc::new(FlowGate::default()),
            paths,
            started: Instant::now(),
        }
    }

    pub fn uptime_millis(&self) -> u64 {
        u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    pub fn try_record(&self, event: BehaviorEvent) -> bool {
        self.try_record_with_flow(event, None)
    }

    /// Atomic best-effort enqueue: the RIL event and its bounded HTML sample
    /// either enter the same worker queue together or are dropped together.
    pub fn try_record_with_flow(&self, event: BehaviorEvent, flow: Option<FlowPageview>) -> bool {
        // Candidates are HTML requests, never distinct people or sessions.
        let has_flow = flow.is_some();
        if has_flow {
            self.flow_candidates.fetch_add(1, Ordering::Relaxed);
        }
        let guard = has_flow.then(|| self.flow_gate.lock()).flatten();
        let observed_at = guard.as_ref().and_then(FlowGuard::observation_time);
        let unavailable = has_flow && observed_at.is_none();
        if unavailable {
            self.flow_dropped.fetch_add(1, Ordering::Relaxed);
        }
        let flow = if unavailable { None } else { flow };
        // Timestamp and enqueue are fenced together against the pump barrier.
        let observed_hour = observed_at.and_then(crate::domain::observation_hour);
        let accepted = match self
            .sender
            .try_send(Message::Event(event, flow, observed_hour))
        {
            Ok(()) => !unavailable,
            Err(TrySendError::Full(_)) | Err(TrySendError::Disconnected(_)) => {
                self.dropped.fetch_add(1, Ordering::Relaxed);
                if has_flow && !unavailable {
                    self.flow_dropped.fetch_add(1, Ordering::Relaxed);
                }
                false
            }
        };
        drop(guard);
        accepted
    }

    /// Best effort, nonblocking finite per-route SQLx completion telemetry.
    /// Does not accept SQL text, request IDs, URLs or user identifiers.
    pub fn try_record_sql(&self, event: SqlCostEvent) -> bool {
        match self.sender.try_send(Message::Sql(event)) {
            Ok(()) => true,
            Err(TrySendError::Full(_)) | Err(TrySendError::Disconnected(_)) => {
                self.dropped.fetch_add(1, Ordering::Relaxed);
                false
            }
        }
    }

    /// Diagnostics only, never called from HTTP request processing.
    /// A barrier event gives a consistent view of every earlier queued event.
    pub fn snapshot_for_diagnostics(&self) -> Option<SketchSnapshot> {
        let (reply, result) = mpsc::channel();
        self.sender.try_send(Message::Snapshot(reply)).ok()?;
        let snapshot = result.recv_timeout(Duration::from_secs(2)).ok()?;
        Some(snapshot.with_dropped(self.dropped.load(Ordering::Relaxed)))
    }

    /// Best-effort aggregation barrier. Only called from a background task,
    /// never on Axum's request executor. Failed persistence must retry the same
    /// batch ID and never replace the already-drained delta.
    pub fn drain_for_persistence(&self) -> Option<RollupDelta> {
        let (reply, response) = mpsc::channel();
        self.sender.try_send(Message::Drain(reply)).ok()?;
        response.recv_timeout(Duration::from_secs(2)).ok()
    }

    pub(crate) fn manage_flow_health(&self) {
        self.flow_gate.manage();
    }
    pub(crate) fn flow_health_started(&self) -> Instant {
        self.flow_gate.created()
    }
    pub(crate) fn activate_flow_health(&self, clock_ms: i64, started: Instant) -> bool {
        self.flow_gate.activate(clock_ms, started)
    }
    pub(crate) fn close_flow_health(&self) {
        self.flow_gate.close();
    }
    /// Enqueue the FIFO barrier immediately; only its reply is asynchronous.
    /// The pump retains the receiver across cancellation of a progress cycle.
    pub(crate) fn start_persistence_drain(
        &self,
        managed: bool,
    ) -> Option<tokio::sync::oneshot::Receiver<RollupDelta>> {
        let guard = if managed {
            let guard = self.flow_gate.lock()?;
            guard.observation_time()?;
            Some(guard)
        } else {
            None
        };
        let (reply, response) = tokio::sync::oneshot::channel();
        self.sender.try_send(Message::DrainAsync(reply)).ok()?;
        drop(guard);
        Some(response)
    }

    /// Serializes against earlier traffic events, then queries the independent
    /// offline path worker; never called from the HTTP finalizer.
    pub fn path_report_for_diagnostics(&self) -> Option<PathReport> {
        self.snapshot_for_diagnostics()?;
        self.paths.report_for_diagnostics()
    }

    /// Call only from an authenticated, CSRF-protected privacy action and a
    /// blocking executor. The result confirms both worker barriers, not an HTTP
    /// authorization or a global multi-instance database erasure.
    pub fn forget_subject_for_privacy(&self, key: VerifiedSubjectKey) -> Option<bool> {
        let (reply, answer) = mpsc::channel();
        self.sender.try_send(Message::Forget(key, reply)).ok()?;
        answer.recv_timeout(Duration::from_secs(2)).ok()
    }

    pub fn dropped_path_events(&self) -> u64 {
        self.paths.dropped_events()
    }

    pub fn dropped_events(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    /// The queue can lose eligible HTML events without affecting HTTP.
    /// A successful enqueue does NOT guarantee downstream PG materialization.
    pub fn flow_coverage_counts(&self) -> (u64, u64) {
        (
            self.flow_candidates.load(Ordering::Relaxed),
            self.flow_dropped.load(Ordering::Relaxed),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{LatencyGroup, RouteCode, StatusGroup};

    fn event() -> BehaviorEvent {
        BehaviorEvent {
            route: RouteCode::Catalog,
            status: StatusGroup::Success,
            latency: LatencyGroup::Under10Ms,
            subject: None,
            at_millis: 10,
        }
    }

    #[test]
    fn producer_is_nonblocking_and_diagnostics_snapshot_is_ordered() {
        let recorder = TrafficRecorder::start(5, 16);
        assert!(recorder.try_record(event()));
        assert!(recorder.try_record(event()));
        let snap = recorder.snapshot_for_diagnostics().expect("worker barrier");
        assert_eq!(snap.total, 2);
        assert_eq!(snap.count_route(RouteCode::Catalog), 2);
        assert_eq!(snap.active_subjects, 0);
        assert_eq!(snap.dropped_events, 0);
    }

    #[test]
    fn persistent_drain_resets_counters_but_not_subject_path() {
        use crate::domain::{RouteCode, VerifiedSubjectKey};
        let recorder = TrafficRecorder::start(5, 16);
        let mut first = event();
        first.subject = Some(VerifiedSubjectKey::from_hmac_digest([7; 16]));
        first.route = RouteCode::Catalog;
        assert!(recorder.try_record(first));
        let batch = recorder.drain_for_persistence().expect("first barrier");
        assert_eq!(batch.route_rows().len(), 1);
        assert!(batch.transition_rows().is_empty());
        assert!(recorder
            .drain_for_persistence()
            .expect("second barrier")
            .is_empty());
        let mut next = first;
        next.route = RouteCode::Books;
        next.at_millis = 300;
        assert!(recorder.try_record(next));
        let subsequent = recorder.drain_for_persistence().expect("path preserved");
        assert_eq!(subsequent.route_rows().len(), 1);
        assert_eq!(subsequent.transition_rows().len(), 1);
    }

    #[test]
    fn trusted_events_reach_independent_path_worker_without_http_sql() {
        use crate::domain::{RouteCode, VerifiedSubjectKey};
        let recorder = TrafficRecorder::start(8, 64);
        for i in 0..20 {
            let mut observed = event();
            observed.route = RouteCode::Unknown;
            observed.status = StatusGroup::ClientError;
            observed.subject = Some(VerifiedSubjectKey::from_hmac_digest([19; 16]));
            observed.at_millis = i * 100;
            assert!(recorder.try_record(observed));
        }
        let report = recorder
            .path_report_for_diagnostics()
            .expect("offline path worker");
        assert_eq!(report.assessed_events, 20);
        assert_eq!(report.active_subjects, 1);
        assert!(report.reject > 0);
        assert_eq!(recorder.dropped_path_events(), 0);
    }

    #[test]
    fn privacy_barrier_erases_subject_and_blocks_inflight_stale_events() {
        use crate::domain::{RouteCode, VerifiedSubjectKey};
        let recorder = TrafficRecorder::start(8, 64);
        let old = VerifiedSubjectKey::from_hmac_digest([41; 16]);
        let new_epoch = VerifiedSubjectKey::from_hmac_digest([42; 16]);
        let mut v = event();
        v.route = RouteCode::Books;
        v.subject = Some(old);
        assert!(recorder.try_record(v));
        assert_eq!(
            recorder
                .path_report_for_diagnostics()
                .unwrap()
                .active_subjects,
            1
        );
        assert_eq!(recorder.forget_subject_for_privacy(old), Some(true));
        assert_eq!(
            recorder
                .path_report_for_diagnostics()
                .unwrap()
                .active_subjects,
            0
        );
        // A request which started before opt-out cannot recreate the old path.
        assert!(recorder.try_record(v));
        let report = recorder.path_report_for_diagnostics().unwrap();
        assert_eq!(report.active_subjects, 0);
        assert_eq!(report.assessed_events, 1);
        // Re-enabling consent uses a different epoch-derived pseudonym.
        v.subject = Some(new_epoch);
        assert!(recorder.try_record(v));
        assert_eq!(
            recorder
                .path_report_for_diagnostics()
                .unwrap()
                .active_subjects,
            1
        );
    }

    #[test]
    fn full_queue_increments_drop_counter_without_blocking() {
        let (sender, _idle_receiver) = mpsc::sync_channel(1);
        let recorder = TrafficRecorder {
            sender,
            dropped: Arc::new(AtomicU64::new(0)),
            flow_candidates: Arc::new(AtomicU64::new(0)),
            flow_dropped: Arc::new(AtomicU64::new(0)),
            flow_gate: Arc::new(FlowGate::default()),
            paths: PathRecorder::start(2, 2),
            started: Instant::now(),
        };
        assert!(recorder.try_record(event()));
        assert!(!recorder.try_record(event()));
        assert_eq!(recorder.dropped_events(), 1);
    }

    #[test]
    fn receiver_disconnect_does_not_break_primary_operation() {
        let (sender, receiver) = mpsc::sync_channel(1);
        drop(receiver);
        let recorder = TrafficRecorder {
            sender,
            dropped: Arc::new(AtomicU64::new(0)),
            flow_candidates: Arc::new(AtomicU64::new(0)),
            flow_dropped: Arc::new(AtomicU64::new(0)),
            flow_gate: Arc::new(FlowGate::default()),
            paths: PathRecorder::start(2, 2),
            started: Instant::now(),
        };
        assert!(!recorder.try_record(event()));
        assert_eq!(recorder.dropped_events(), 1);
    }

    #[test]
    fn flow_02_queue_loss_is_not_confused_with_other_dropped_events() {
        use tor_contracts::flow::{AcquisitionChannel, RouteSurface};
        // An idle channel makes saturation deterministic.
        let (sender, _idle_receiver) = mpsc::sync_channel(1);
        let recorder = TrafficRecorder {
            sender,
            dropped: Arc::new(AtomicU64::new(0)),
            flow_candidates: Arc::new(AtomicU64::new(0)),
            flow_dropped: Arc::new(AtomicU64::new(0)),
            flow_gate: Arc::new(FlowGate::default()),
            paths: PathRecorder::start(2, 2),
            started: Instant::now(),
        };
        let page = FlowPageview {
            surface: RouteSurface::Catalogue,
            acquisition_hint: AcquisitionChannel::DirectOrUnknown,
        };
        assert_eq!(recorder.flow_coverage_counts(), (0, 0));
        assert!(recorder.try_record_with_flow(event(), Some(page)));
        assert!(!recorder.try_record_with_flow(event(), Some(page)));
        assert!(!recorder.try_record(event()));
        assert_eq!(recorder.flow_coverage_counts(), (2, 1));
        assert_eq!(recorder.dropped_events(), 2);
    }

    #[test]
    fn sql_samples_are_drained_with_the_same_retryable_rollup_barrier() {
        let recorder = TrafficRecorder::start(8, 16);
        assert!(recorder.try_record_sql(SqlCostEvent {
            route: RouteCode::Books,
            observed_queries: 2,
            sqlx_elapsed_us: 900,
        }));
        let delta = recorder.drain_for_persistence().unwrap();
        assert_eq!(delta.sql_rows().len(), 1);
        assert_eq!(delta.sql_rows()[0].observed_queries, 2);
        assert_eq!(delta.sql_rows()[0].sqlx_elapsed_us, 900);
        assert!(recorder.drain_for_persistence().unwrap().is_empty());
    }
    #[test]
    fn flow_02_uses_same_nonblocking_queue_and_keeps_visit_window_across_drains() {
        use tor_contracts::flow::{AcquisitionChannel, RouteSurface};
        let recorder = TrafficRecorder::start(8, 32);
        let page = FlowPageview {
            surface: RouteSurface::Catalogue,
            acquisition_hint: AcquisitionChannel::ExternalOrganicSearch,
        };
        let mut first = event();
        first.subject = Some(VerifiedSubjectKey::from_hmac_digest([51; 16]));
        first.at_millis = 100;
        assert!(recorder.try_record_with_flow(first, Some(page)));
        let mut second = first;
        second.at_millis = 200;
        assert!(recorder.try_record_with_flow(second, Some(page)));
        let mut anonymous = second;
        anonymous.subject = None;
        assert!(recorder.try_record_with_flow(anonymous, Some(page)));
        let first_batch = recorder.drain_for_persistence().unwrap();
        let row = first_batch.flow_rows()[0];
        assert_eq!(row.html_requests, 3);
        assert_eq!(row.opted_in_html_requests, 2);
        assert_eq!(row.observed_opted_in_visit_starts, 0);
        assert!(recorder
            .drain_for_persistence()
            .unwrap()
            .flow_rows()
            .is_empty());

        let mut later = first;
        later.at_millis = 1_800_201;
        assert!(recorder.try_record_with_flow(later, Some(page)));
        let next_batch = recorder.drain_for_persistence().unwrap();
        assert_eq!(next_batch.flow_rows()[0].observed_opted_in_visit_starts, 1);

        assert_eq!(
            recorder.forget_subject_for_privacy(first.subject.unwrap()),
            Some(true)
        );
        assert!(recorder.try_record_with_flow(later, Some(page)));
        let revoked = recorder.drain_for_persistence().unwrap();
        assert_eq!(revoked.flow_rows()[0].opted_in_html_requests, 0);
        assert_eq!(revoked.flow_rows()[0].html_requests, 1);
    }
}

#[cfg(test)]
#[path = "recorder/drain_tests.rs"]
mod drain_tests;
