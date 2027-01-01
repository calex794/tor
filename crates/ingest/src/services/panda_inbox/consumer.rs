//! Explicit server-side consumer entry points; no public/private HTTP route.
use super::PandaInbox;
use crate::domain::{
    panda_community::{check_scope, classify, Consumption},
    panda_inbox::{InboxError, Scope},
};
use serde_json::Value;

impl PandaInbox {
    /// A bounded page of durable references. A scheduler may continue after
    /// the last ID and wrap to -1 at the end; unsupported rows remain pending.
    pub async fn pending_promo_ids(
        &self,
        scope: Scope,
        after: i64,
        limit: i64,
    ) -> Result<Vec<i64>, InboxError> {
        self.repository.pending_promo_ids(scope, after, limit).await
    }

    /// Decrypt exact persisted data, apply only the supported restrictive
    /// projection, and remove the source row in the same SQL transaction.
    /// Two readers may decrypt concurrently; only one can finish.
    /// Corrupt envelopes and unsupported events are never acknowledged.
    pub async fn consume_promo(
        &self,
        scope: Scope,
        id: i64,
    ) -> Result<Consumption, InboxError> {
        check_scope(scope)?;
        let Some(envelope) = self.repository.promo_envelope(scope, id).await? else {
            return Ok(Consumption::Missing);
        };
        let plaintext = self.key.open(scope, id, &envelope)?;
        let event: Value = serde_json::from_slice(&plaintext).map_err(|_| InboxError::Invalid)?;
        let Some(action) = classify(scope, id, &event)? else {
            return Ok(Consumption::Unsupported);
        };
        self.repository.finish_promo(scope, id, &envelope, action).await
    }
}
