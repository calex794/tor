//! HOME-03B: read-only, nonfinancial mixed shelf use case.
use crate::domain::{
    editorial::{EditorialError, HomeCard, Viewer},
    home_pacing::{CampaignTarget, PacingSnapshot},
    home_policy::HomePolicy,
};
use async_trait::async_trait;
use tor_contracts::recommendation::ReaderInterests;

/// One request can reserve at most this many canonical homepage identities.
pub const MAX_HOME_EXCLUSIONS: usize = tor_contracts::recommendation::MAX_HOME_RESERVATIONS;

pub(crate) fn validate_exclusions(ids: &[i64]) -> Result<(), EditorialError> {
    if ids.len() > MAX_HOME_EXCLUSIONS || ids.iter().any(|&id| id <= 0) {
        return Err(EditorialError::Invalid);
    }
    Ok(())
}

#[async_trait]
pub trait HomeShelfStore: Send + Sync {
    async fn home_cards(&self, viewer: Option<&Viewer>) -> Result<Vec<HomeCard>, EditorialError>;

    async fn home_cards_with_pacing(
        &self,
        viewer: Option<&Viewer>,
        _pacing: Option<&PacingSnapshot>,
    ) -> Result<Vec<HomeCard>, EditorialError> {
        self.home_cards(viewer).await
    }

    async fn home_cards_with_interests(
        &self,
        viewer: Option<&Viewer>,
        pacing: Option<&PacingSnapshot>,
        _interests: Option<&ReaderInterests>,
    ) -> Result<Vec<HomeCard>, EditorialError> {
        self.home_cards_with_pacing(viewer, pacing).await
    }

    async fn home_cards_excluding(
        &self,
        viewer: Option<&Viewer>,
        pacing: Option<&PacingSnapshot>,
        interests: Option<&ReaderInterests>,
        excluded: &[i64],
    ) -> Result<Vec<HomeCard>, EditorialError> {
        // A store without exclusion support must not silently ignore the set.
        if !excluded.is_empty() {
            return Err(EditorialError::Unavailable);
        }
        self.home_cards_with_interests(viewer, pacing, interests)
            .await
    }

    async fn home_cards_configured(
        &self,
        viewer: Option<&Viewer>,
        pacing: Option<&PacingSnapshot>,
        interests: Option<&ReaderInterests>,
        excluded: &[i64],
        policy: HomePolicy,
    ) -> Result<Vec<HomeCard>, EditorialError> {
        if policy != HomePolicy::default() {
            return Err(EditorialError::Unavailable);
        }
        self.home_cards_excluding(viewer, pacing, interests, excluded)
            .await
    }

    async fn home_pacing_targets(&self) -> Result<Vec<CampaignTarget>, EditorialError> {
        Err(EditorialError::Unavailable)
    }
}

pub struct HomeShelf<'a> {
    store: &'a dyn HomeShelfStore,
}

impl<'a> HomeShelf<'a> {
    pub fn new(store: &'a dyn HomeShelfStore) -> Self {
        Self { store }
    }

    pub async fn cards(&self, viewer: Option<&Viewer>) -> Result<Vec<HomeCard>, EditorialError> {
        self.cards_with_pacing(viewer, None).await
    }

    pub async fn cards_with_pacing(
        &self,
        viewer: Option<&Viewer>,
        pacing: Option<&PacingSnapshot>,
    ) -> Result<Vec<HomeCard>, EditorialError> {
        if viewer.is_some_and(|viewer| viewer.user_id <= 0) {
            return Err(EditorialError::Invalid);
        }
        self.cards_with_interests(viewer, pacing, None).await
    }

    pub async fn cards_with_interests(
        &self,
        viewer: Option<&Viewer>,
        pacing: Option<&PacingSnapshot>,
        interests: Option<&ReaderInterests>,
    ) -> Result<Vec<HomeCard>, EditorialError> {
        self.cards_excluding(viewer, pacing, interests, &[]).await
    }

    pub async fn cards_excluding(
        &self,
        viewer: Option<&Viewer>,
        pacing: Option<&PacingSnapshot>,
        interests: Option<&ReaderInterests>,
        excluded: &[i64],
    ) -> Result<Vec<HomeCard>, EditorialError> {
        self.cards_configured(viewer, pacing, interests, excluded, HomePolicy::default())
            .await
    }

    pub async fn cards_configured(
        &self,
        viewer: Option<&Viewer>,
        pacing: Option<&PacingSnapshot>,
        interests: Option<&ReaderInterests>,
        excluded: &[i64],
        policy: HomePolicy,
    ) -> Result<Vec<HomeCard>, EditorialError> {
        validate_exclusions(excluded)?;
        if viewer.is_some_and(|viewer| viewer.user_id <= 0) {
            return Err(EditorialError::Invalid);
        }
        self.store
            .home_cards_configured(viewer, pacing, interests, excluded, policy)
            .await
    }

    pub async fn pacing_targets(&self) -> Result<Vec<CampaignTarget>, EditorialError> {
        self.store.home_pacing_targets().await
    }
}
