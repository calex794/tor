use super::QueueProbe;
use std::time::Duration;
use tokio::{sync::oneshot, task::JoinHandle};

pub struct ObservationCollector {
    pub(super) join: JoinHandle<()>,
    pub(super) stop: oneshot::Sender<oneshot::Sender<bool>>,
    pub(super) probe: QueueProbe,
    pub(super) compact: Option<super::CompactWorker>,
    pub(super) compact_required: bool,
}
impl ObservationCollector {
    /// Forced termination never retires an epoch or certifies its tail.
    pub fn abort(self) {
        self.probe.gate.disable();
        self.join.abort();
        if let Some(compact) = self.compact {
            compact.abort();
        }
    }
    pub fn probe(&self) -> QueueProbe {
        self.probe.clone()
    }
    /// Invoke only after the real HTTP server stopped accepting and drained all
    /// requests. A true result means a *durable retirement acknowledgement*,
    /// not that every queued observation reached PostgreSQL. Inspect the
    /// snapshot's persisted/failed/dropped counters and durable hourly health
    /// before claiming complete measurement. Drop/abort is not this witness.
    pub async fn shutdown_after_http_drained(mut self) -> bool {
        // Keep the shared epoch alive while the independent durable queue drains.
        let compact_clean = match self.compact.take() {
            Some(compact) => compact.shutdown_after_http_drained().await,
            None => !self.compact_required,
        };
        if !compact_clean {
            tracing::warn!("FLOW compact stopped without projection acknowledgement");
            if self.compact_required {
                // A failed durable drain is not a clean retirement witness.
                self.probe.gate.disable();
                self.join.abort();
                return false;
            }
        }
        let (ack, done) = oneshot::channel();
        if self.stop.send(ack).is_err() {
            return false;
        }
        let wait = async {
            let clean = done.await.unwrap_or(false);
            clean && (&mut self.join).await.is_ok()
        };
        match tokio::time::timeout(Duration::from_secs(4), wait).await {
            Ok(true) => !self.compact_required || compact_clean,
            _ => {
                self.join.abort();
                false
            }
        }
    }
}
