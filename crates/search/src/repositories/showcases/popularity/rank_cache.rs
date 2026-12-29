//! One shared complete generation, explicit background refresh only.
use super::{HomeRankGeneration, HomeRankPeriod, PgShowcases};
use crate::domain::{SearchBook, SearchError};
use crate::services::showcases::MAX_SHOWCASE_SIZE;
use sqlx::PgPool;
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::Mutex as AsyncMutex;

const MAX_AGE: Duration = Duration::from_secs(900);
const REFRESH_INTERVAL: Duration = Duration::from_secs(300);

#[derive(Default)]
struct State {
    published: Option<(Instant, Arc<HomeRankGeneration>)>,
    last_attempt: Option<Instant>,
}

#[derive(Clone)]
pub struct HomeRanksCache {
    store: PgShowcases,
    state: Arc<Mutex<State>>,
    refresh_gate: Arc<AsyncMutex<()>>,
}

impl HomeRanksCache {
    pub fn new(pool: PgPool) -> Self {
        Self {
            store: PgShowcases::new(pool),
            state: Arc::new(Mutex::new(State::default())),
            refresh_gate: Arc::new(AsyncMutex::new(())),
        }
    }

    /// The explicit worker calls this, never the HTTP handler. Concurrent
    /// calls coalesce; a cancelled build drops the gate without publication.
    /// No lock on the request snapshot is held during database I/O.
    pub async fn refresh(&self) -> Result<bool, SearchError> {
        let Ok(_gate) = self.refresh_gate.try_lock() else {
            return Ok(false);
        };
        {
            let mut state = self.state.lock().map_err(|_| SearchError::Unavailable)?;
            let now = Instant::now();
            if state
                .last_attempt
                .is_some_and(|last| now.saturating_duration_since(last) < REFRESH_INTERVAL)
            {
                return Ok(false);
            }
            state.last_attempt = Some(now);
        }
        let generation = self.store.build_home_rank_generation().await?;
        let mut state = self.state.lock().map_err(|_| SearchError::Unavailable)?;
        state.published = Some((Instant::now(), Arc::new(generation)));
        Ok(true)
    }

    pub fn snapshot(&self) -> Option<Arc<HomeRankGeneration>> {
        let state = self.state.try_lock().ok()?;
        let (published, generation) = state.published.as_ref()?;
        (published.elapsed() < MAX_AGE).then(|| generation.clone())
    }

    /// Fast bounded live hydration; a cold/expired/failed rank does not
    /// trigger any computation or raw history scan from a request.
    pub async fn cards(
        &self,
        period: HomeRankPeriod,
        digest: Option<[u8; 32]>,
        limit: usize,
    ) -> Result<Vec<SearchBook>, SearchError> {
        Ok(self
            .ranked_cards(period, digest, limit)
            .await?
            .into_iter()
            .map(|(book, _)| book)
            .collect())
    }

    /// The score and its hydrated card come from the same immutable generation.
    pub async fn ranked_cards(
        &self,
        period: HomeRankPeriod,
        digest: Option<[u8; 32]>,
        limit: usize,
    ) -> Result<Vec<(SearchBook, u64)>, SearchError> {
        if !(1..=MAX_SHOWCASE_SIZE).contains(&limit) {
            return Err(SearchError::Invalid);
        }
        let Some(snapshot) = self.snapshot() else {
            return Ok(Vec::new());
        };
        let ids = snapshot
            .entries(period)
            .iter()
            .map(|entry| entry.book_id)
            .collect::<Vec<_>>();
        let books = self
            .store
            .clone()
            .with_session_digest(digest)
            .live_ranked_public(&ids, limit)
            .await?;
        books
            .into_iter()
            .map(|book| {
                let score = snapshot
                    .entries(period)
                    .iter()
                    .find(|entry| entry.book_id == book.id)
                    .ok_or(SearchError::Unavailable)?
                    .score;
                Ok((book, score))
            })
            .collect()
    }
}
