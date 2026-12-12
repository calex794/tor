//! HOME-03B: read-only, nonfinancial mixed shelf use case.
use crate::domain::editorial::{EditorialError, HomeCard, Viewer};
use async_trait::async_trait;

#[async_trait]
pub trait HomeShelfStore: Send + Sync {
    async fn home_cards(&self, viewer: Option<&Viewer>) -> Result<Vec<HomeCard>, EditorialError>;
}

pub struct HomeShelf<'a> {
    store: &'a dyn HomeShelfStore,
}

impl<'a> HomeShelf<'a> {
    pub fn new(store: &'a dyn HomeShelfStore) -> Self {
        Self { store }
    }

    pub async fn cards(&self, viewer: Option<&Viewer>) -> Result<Vec<HomeCard>, EditorialError> {
        if viewer.is_some_and(|viewer| viewer.user_id <= 0) {
            return Err(EditorialError::Invalid);
        }
        self.store.home_cards(viewer).await
    }
}
