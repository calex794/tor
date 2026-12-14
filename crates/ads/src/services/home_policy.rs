//! HOME-05F2: validated versioned administration use case.
use crate::domain::{
    editorial::{valid_command_key, Administrator, EditorialError},
    home_policy::{HomePolicyCommand, HomePolicyRevision},
};
use async_trait::async_trait;

pub const HISTORY_PAGE_SIZE: usize = 20;

#[derive(Debug)]
pub struct HomePolicyPage {
    pub current: HomePolicyRevision,
    pub history: Vec<HomePolicyRevision>,
    pub next_before: Option<i64>,
}

#[async_trait]
pub trait HomePolicyStore: Send + Sync {
    async fn current_home_policy(&self) -> Result<HomePolicyRevision, EditorialError>;

    async fn home_policy_page(
        &self,
        before: Option<i64>,
    ) -> Result<HomePolicyPage, EditorialError>;

    async fn change_home_policy(
        &self,
        administrator: &Administrator,
        key: &str,
        command: HomePolicyCommand,
    ) -> Result<HomePolicyRevision, EditorialError>;
}

pub struct HomePolicies<'a> {
    store: &'a dyn HomePolicyStore,
}

impl<'a> HomePolicies<'a> {
    pub fn new(store: &'a dyn HomePolicyStore) -> Self {
        Self { store }
    }

    pub async fn current(&self) -> Result<HomePolicyRevision, EditorialError> {
        self.store.current_home_policy().await
    }

    pub async fn page(&self, before: Option<i64>) -> Result<HomePolicyPage, EditorialError> {
        if before.is_some_and(|revision| revision <= 0) {
            return Err(EditorialError::Invalid);
        }
        self.store.home_policy_page(before).await
    }

    pub async fn execute(
        &self,
        administrator: &Administrator,
        key: &str,
        command: HomePolicyCommand,
    ) -> Result<HomePolicyRevision, EditorialError> {
        if administrator.user_id <= 0 || !valid_command_key(key) || !command.valid() {
            return Err(EditorialError::Invalid);
        }
        self.store
            .change_home_policy(administrator, key, command)
            .await
    }
}
