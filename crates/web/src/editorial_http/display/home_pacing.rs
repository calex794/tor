//! One process-local, aggregate-only pacing snapshot. A cold homepage never
//! waits for FLOW health/reporting SQL. The refresh is read-only and bounded.
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tor_ads::{
    domain::home_pacing::{Evidence, OrganicReadingSnapshot, PacingSnapshot},
    repositories::editorial::PgEditorial,
    services::home::HomeShelf,
};
use tor_reading::repositories::audience::{CompletionReturnReport, PgAudience};
use tor_recommendations::repositories::exposure::{PgExposure, PgFlowEngine};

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
    flow: PgFlowEngine,
    audience: PgAudience,
    state: Arc<Mutex<State>>,
}

impl HomePacingCache {
    pub(super) fn new(
        store: PgEditorial,
        exposure: PgExposure,
        flow: PgFlowEngine,
        audience: PgAudience,
    ) -> Self {
        Self {
            store,
            exposure,
            flow,
            audience,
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
            if let Ok(mut state) = cache.state.lock()
                && state.next_refresh == Some(reservation)
            {
                // A failed refresh removes the previous snapshot. Even
                // before this, serving checks the live revision and age.
                state.snapshot = next;
            }
        }));
        existing
    }

    async fn refresh(&self) -> Option<PacingSnapshot> {
        let campaigns = self.refresh_campaigns().await;
        // The existing detached refresh owns the only organic rank snapshot.
        // Never block a homepage, wait for analytics admission or reserve a
        // new connection while the pool has no spare capacity.
        let reading = tokio::time::timeout(Duration::from_millis(200), self.refresh_reading())
            .await
            .ok()
            .flatten();
        match (campaigns, reading) {
            (base, Some(reading)) => Some(base.unwrap_or_default().with_reading(reading)),
            (base, None) => base,
        }
    }

    fn spare_pool(&self) -> bool {
        let (size, idle) = self.flow.pool_snapshot();
        idle >= 2 && size >= 2
    }

    async fn refresh_reading(&self) -> Option<OrganicReadingSnapshot> {
        if !self.spare_pool() {
            return None;
        }
        let _permit = crate::flow_navigation::admit()?;
        let captured = time::OffsetDateTime::now_utc().unix_timestamp();
        let ids = self.flow.reading_rank_candidates().await.ok()?;
        if ids.is_empty() || !self.spare_pool() {
            return None;
        }
        let report = self.audience.ranking_completion_returns(&ids).await.ok()?;
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        if now < captured || now / 86400 != captured / 86400 {
            return None;
        }
        OrganicReadingSnapshot::new(captured, qualified_readership(&ids, &report))
    }

    async fn refresh_campaigns(&self) -> Option<PacingSnapshot> {
        let targets = HomeShelf::new(&self.store).pacing_targets().await.ok()?;
        if targets.is_empty() {
            return Some(PacingSnapshot::default());
        }
        let pairs = targets
            .iter()
            .map(|target| (target.campaign_id, target.book_id))
            .collect::<Vec<_>>();
        let observed = self.exposure.home_observation_snapshot(&pairs).await.ok()?;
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

// Provisional positive popularity/continuation hint, not a quality score.
// Two independently mature retained C cohorts, each >=20 account-book
// pairs and >=10% verified return. No estimate from raw time or guests.
fn qualified_readership(ids: &[i64], report: &CompletionReturnReport) -> Vec<i64> {
    if report.days != 30 || ids.len() > 20 || report.cohorts.len() != 2 * ids.len() {
        return Vec::new();
    }
    ids.iter()
        .copied()
        .filter(|id| {
            [7, 30].into_iter().all(|horizon| {
                let mut rows = report
                    .cohorts
                    .iter()
                    .filter(|r| r.book_id == *id && r.horizon == horizon);
                let first = rows.next();
                rows.next().is_none()
                    && first.and_then(|r| r.counts).is_some_and(|c| {
                        c.enrolled_pairs >= 20
                            && (0..=c.enrolled_pairs).contains(&c.returned_pairs)
                            && i128::from(c.returned_pairs) * 10 >= i128::from(c.enrolled_pairs)
                    })
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn organic_boost_requires_two_mature_supported_return_samples() {
        use tor_reading::repositories::audience::{CompletionCohort, CompletionCohortCounts};

        let mut report = CompletionReturnReport {
            days: 30,
            closed_before_day: "2026-12-19".into(),
            cohorts: Vec::new(),
        };
        for (book, eligible, d7, d30) in [(1, 20, 2, 2), (2, 19, 19, 19), (3, 40, 4, 3)] {
            for (horizon, returned) in [(7, d7), (30, d30)] {
                report.cohorts.push(CompletionCohort {
                    book_id: book,
                    horizon,
                    from_day: String::new(),
                    until_day: String::new(),
                    counts: Some(CompletionCohortCounts {
                        enrolled_pairs: eligible,
                        returned_pairs: returned,
                    }),
                });
            }
        }
        assert_eq!(qualified_readership(&[1, 2, 3], &report), [1]);
        report.cohorts[1].counts = None;
        assert!(qualified_readership(&[1, 2, 3], &report).is_empty());
        report.cohorts.pop();
        assert!(qualified_readership(&[1, 2, 3], &report).is_empty());
    }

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
