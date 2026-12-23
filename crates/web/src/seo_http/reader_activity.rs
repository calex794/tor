//! Process-local scheduling hint for SEO. Reader requests never wait for
//! the sweep or one another, and no identities or content are retained.
use std::{
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};

pub(crate) static READERS: Activity = Activity(AtomicUsize::new(0));

#[derive(Default)]
pub(crate) struct Activity(AtomicUsize);

#[must_use]
pub(crate) struct Reading<'a>(&'a AtomicUsize);

impl Activity {
    pub(crate) fn enter(&self) -> Reading<'_> {
        self.0.fetch_add(1, Ordering::Relaxed);
        Reading(&self.0)
    }

    pub(super) fn concurrent(&self) -> bool {
        self.0.load(Ordering::Relaxed) >= 2
    }

    /// Only the background task sleeps, before it acquires a connection or
    /// starts a source read. Bound the wait even under continuous traffic.
    pub(super) async fn yield_to_readers(&self) {
        for _ in 0..5 {
            if self.0.load(Ordering::Relaxed) == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(4)).await;
        }
    }
}

impl Drop for Reading<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use tokio::time::timeout;

    #[tokio::test]
    async fn cancellation_releases_activity_and_continuous_reads_cannot_starve_seo() {
        let activity = Arc::new(Activity::default());
        let first = activity.enter();
        let other = activity.clone();
        let (ready, active) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(async move {
            let _reading = other.enter();
            ready.send(()).unwrap();
            std::future::pending::<()>().await;
        });
        active.await.unwrap();
        assert!(activity.concurrent());
        let wait = activity.yield_to_readers();
        tokio::pin!(wait);
        assert!(timeout(Duration::ZERO, &mut wait).await.is_err());
        timeout(Duration::from_secs(1), wait).await.unwrap();
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        assert!(!activity.concurrent());
        drop(first);
        assert_eq!(activity.0.load(Ordering::Relaxed), 0);
        timeout(Duration::ZERO, activity.yield_to_readers())
            .await
            .unwrap();
    }
}
