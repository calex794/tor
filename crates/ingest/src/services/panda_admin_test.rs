//! F60/CORE-006: only typed actions on a server-selected test target.
use crate::{
    domain::{
        panda_admin_test::{valid_request_id, Action, Revisions, Target, View},
        panda_inbox::InboxError,
    },
    repositories::panda_admin_test::PgPandaAdminTest,
};

pub struct PandaAdminTest {
    repository: PgPandaAdminTest,
}

impl PandaAdminTest {
    pub fn new(repository: PgPandaAdminTest) -> Self {
        Self { repository }
    }

    pub async fn view(
        &self,
        digest: &[u8; 32],
        target: Target,
    ) -> Result<Option<View>, InboxError> {
        self.repository.view(digest, target).await
    }

    pub async fn change(
        &self,
        digest: &[u8; 32],
        target: Target,
        expected: Revisions,
        action: Action<'_>,
    ) -> Result<(), InboxError> {
        if !expected.valid()
            || matches!(action, Action::Enqueue(request) if !valid_request_id(request))
        {
            return Err(InboxError::Invalid);
        }
        self.repository
            .change(digest, target, expected, action)
            .await
    }
}
