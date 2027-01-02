//! F56: consume an authenticated stored envelope, not caller-provided JSON.
use super::PandaInbox;
use crate::domain::{
    panda_admin_link::{classify, scope, LinkConsumption},
    panda_admin_test::Target,
    panda_inbox::InboxError,
};
use serde_json::Value;

impl PandaInbox {
    /// Bounded scan for the operator-managed consumer. Use the same
    /// configured test target as the web and delivery acceptance adapters.
    pub async fn pending_admin_link_ids(
        &self,
        target: Target,
        after: i64,
        limit: i64,
    ) -> Result<Vec<i64>, InboxError> {
        self.repository
            .pending_admin_link_ids(target, after, limit)
            .await
    }

    /// One ordered page. This scan hint never acknowledges Telegram updates.
    /// Restart at the beginning after a short page. Unrelated rows stay intact.
    pub async fn scan_admin_links(
        &self,
        target: Target,
        after: i64,
        limit: i64,
    ) -> Result<i64, InboxError> {
        let ids = self.pending_admin_link_ids(target, after, limit).await?;
        let full = ids.len() as i64 == limit;
        let mut last = -1;
        for id in ids {
            self.consume_admin_link(target, id).await?;
            last = id;
        }
        Ok(if full { last } else { -1 })
    }

    /// The encrypted inbox is the only input. No arbitrary event or actor
    /// is accepted. An unsupported event remains for its future consumer.
    /// Final web password proof, consent and login are separate operations.
    pub async fn consume_admin_link(
        &self,
        target: Target,
        id: i64,
    ) -> Result<LinkConsumption, InboxError> {
        let Some(envelope) = self.repository.admin_link_envelope(target, id).await? else {
            return Ok(LinkConsumption::Missing);
        };
        let plaintext = self.key.open(scope(target), id, &envelope)?;
        let event: Value = serde_json::from_slice(&plaintext).map_err(|_| InboxError::Invalid)?;
        let Some(action) = classify(target, id, &event)? else {
            return Ok(LinkConsumption::Unsupported);
        };
        self.repository
            .finish_admin_link(target, id, &envelope, action)
            .await
    }
}
