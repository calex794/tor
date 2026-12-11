//! One process-local, aggregate-only pacing snapshot. A cold homepage never
//! waits for FLOW health/reporting SQL. The refresh is read-only and bounded.
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tor_ads::{
    domain::home_pacing::{Evidence, PacingSnapshot},
    repositories::editorial::PgEditorial,
    services::home::HomeShelf,
};
use tor_recommendations::repositories::exposure::PgExposure;

const REFRESH_INTERVAL: Duration = Duration::from_secs(60);
const REFRESH_DEADLINE: Duration = Duration::from_secs(2);

#[derive(Default)]
struct State {
    snapshot: Option<Arc<PacingSnapshot>>,
    next_refresh: Option<Instant>,
}

impl State {
    fn reserve(&mut self, now: Instant) -> Option<Instant> {
        if self.next_refresh.is_some_and(|next| now < next) {
            return None;
        }
        let next = now + REFRESH_INTERVAL;
        self.next_refresh = Some(next);
        Some(next)
    }
}

#[derive(Clone)]
pub(super) struct HomePacingCache {
    store: PgEditorial,
    exposure: PgExposure,
    state: Arc<Mutex<State>>,
}

impl HomePacingCache {
    pub(super) fn new(store: PgEditorial, exposure: PgExposure) -> Self {
        Self {
            store,
            exposure,
            state: Arc::new(Mutex::new(State::default())),
        }
    }

    pub(super) fn snapshot(&self) -> Option<Arc<PacingSnapshot>> {
        // Never block a request on a refresh or hold a lock across await.
        let mut state = self.state.try_lock().ok()?;
        let existing = state.snapshot.clone();
        let Some(reservation) = state.reserve(Instant::now()) else {
            return existing;
        };
        drop(state);
        let cache = self.clone();
        // Detaching is safe for this bounded read-only refresh: cancellation
        // does not mutate data, issue observations, or certify worker health.
        drop(tokio::spawn(async move {
            let next = tokio::time::timeout(REFRESH_DEADLINE, cache.refresh())
                .await
                .ok()
                .flatten()
                .map(Arc::new);
            if let Ok(mut state) = cache.state.lock() {
                if state.next_refresh == Some(reservation) {
                    // A failed refresh removes the previous snapshot. Even
                    // before this, serving checks the live revision and age.
                    state.snapshot = next;
                }
            }
        }));
        existing
    }

    async fn refresh(&self) -> Option<PacingSnapshot> {
        let targets = HomeShelf::new(&self.store).pacing_targets().await.ok()?;
        if targets.is_empty() {
            return Some(PacingSnapshot::default());
        }
        let pairs = targets
            .iter()
            .map(|target| (target.campaign_id, target.book_id))
            .collect::<Vec<_>>();
        let observed = self
            .exposure
            .home_observation_snapshot(&pairs)
            .await
            .ok()?;
        if !observed.healthy || observed.rows.len() != targets.len() {
            return None;
        }
        let records = targets
            .into_iter()
            .map(|target| {
                let row = observed.rows.iter().find(|row| {
                    row.campaign_id == target.campaign_id && row.book_id == target.book_id
                })?;
                Some((
                    target,
                    Evidence {
                        campaign_id: row.campaign_id,
                        book_id: row.book_id,
                        until_epoch: observed.until_epoch,
                        checked_at_epoch: observed.checked_at_epoch,
                        observed_views: row.observed_views,
                    },
                ))
            })
            .collect::<Option<Vec<_>>>()?;
        PacingSnapshot::new(records)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cold_and_concurrent_requests_reserve_at_most_one_refresh_per_minute() {
        let mut state = State::default();
        let now = Instant::now();
        assert_eq!(state.reserve(now), Some(now + REFRESH_INTERVAL));
        assert_eq!(state.reserve(now), None);
        assert_eq!(state.reserve(now + Duration::from_secs(59)), None);
        assert_eq!(
            state.reserve(now + REFRESH_INTERVAL),
            Some(now + REFRESH_INTERVAL * 2)
        );
    }
}
