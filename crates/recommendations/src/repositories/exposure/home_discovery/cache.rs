//! One shared, aggregate-only, process-local refresh. Never cache a profile.
use super::{HomeDiscoverySnapshot, PgExposure};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const REFRESH_INTERVAL: Duration = Duration::from_secs(60);
const MAX_AGE: Duration = Duration::from_secs(120);

#[derive(Default)]
struct State {
    snapshot: Option<(Instant, Arc<HomeDiscoverySnapshot>)>,
    next_refresh: Option<Instant>,
}

impl State {
    fn current(&self, now: Instant) -> Option<Arc<HomeDiscoverySnapshot>> {
        let (published, snapshot) = self.snapshot.as_ref()?;
        (now.saturating_duration_since(*published) < MAX_AGE).then(|| snapshot.clone())
    }

    fn reserve(&mut self, now: Instant) -> Option<Instant> {
        if self.next_refresh.is_some_and(|next| now < next) {
            return None;
        }
        let next = now + REFRESH_INTERVAL;
        self.next_refresh = Some(next);
        Some(next)
    }

    fn complete(
        &mut self,
        reservation: Instant,
        now: Instant,
        result: Option<HomeDiscoverySnapshot>,
    ) {
        if self.next_refresh == Some(reservation) {
            self.snapshot = result
                .filter(|snapshot| snapshot.healthy)
                .map(|snapshot| (now, Arc::new(snapshot)));
        }
    }
}

#[derive(Clone)]
pub struct HomeDiscoveryCache {
    store: PgExposure,
    state: Arc<Mutex<State>>,
}

impl HomeDiscoveryCache {
    pub fn new(store: PgExposure) -> Self {
        Self {
            store,
            state: Arc::new(Mutex::new(State::default())),
        }
    }

    /// The caller must verify the live session and reapply all discovery gates.
    /// No visitor waits for the bounded, read-only global FLOW aggregation.
    pub fn snapshot(&self) -> Option<Arc<HomeDiscoverySnapshot>> {
        let mut state = self.state.try_lock().ok()?;
        let now = Instant::now();
        let current = state.current(now);
        let reservation = state.reserve(now);
        drop(state);
        if let Some(reservation) = reservation {
            let cache = self.clone();
            drop(tokio::spawn(async move {
                let result = cache.store.home_underexposed_snapshot().await.ok();
                if let Ok(mut state) = cache.state.lock() {
                    state.complete(reservation, Instant::now(), result);
                }
            }));
        }
        current
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(healthy: bool) -> HomeDiscoverySnapshot {
        HomeDiscoverySnapshot {
            checked_at_epoch: 7200,
            until_epoch: 3600,
            healthy,
            rows: Vec::new(),
        }
    }

    #[test]
    fn one_refresh_per_interval_and_failure_or_age_clears_evidence() {
        let now = Instant::now();
        let mut state = State::default();
        assert!(state.current(now).is_none());
        let first = state.reserve(now).unwrap();
        for _ in 0..1000 {
            assert!(state.reserve(now).is_none());
        }
        state.complete(first, now, Some(sample(true)));
        assert!(state.current(now).is_some());
        assert!(state.current(now + MAX_AGE).is_none());
        let later = now + REFRESH_INTERVAL;
        let second = state.reserve(later).unwrap();
        state.complete(first, later, None);
        assert!(state.current(later).is_some());
        state.complete(second, later, Some(sample(false)));
        assert!(state.current(later).is_none());
        let latest = later + REFRESH_INTERVAL;
        let third = state.reserve(latest).unwrap();
        state.complete(third, latest, Some(sample(true)));
        assert!(state.current(latest).is_some());
        let fourth = state.reserve(latest + REFRESH_INTERVAL).unwrap();
        state.complete(fourth, latest + REFRESH_INTERVAL, None);
        assert!(state.current(latest + REFRESH_INTERVAL).is_none());
    }
}
