//! Authenticated, bounded intake; no Telegram action or user rights granted.
use crate::domain::panda_inbox::{
    validated_event, Cursor, InboxError, Scope, MAX_BATCH, MAX_UPDATES,
};
use crate::repositories::panda_inbox::PgPandaInbox;
use serde_json::Value;
use std::sync::Arc;
use zeroize::Zeroizing;

mod admin_link;
mod consumer;
mod crypto;
mod delivery;
pub use crypto::EnvelopeKey;

#[derive(Clone)]
pub struct PandaInbox {
    repository: PgPandaInbox,
    key: Arc<EnvelopeKey>,
}

impl PandaInbox {
    pub fn new(repository: PgPandaInbox, key: EnvelopeKey) -> Self {
        Self {
            repository,
            key: Arc::new(key),
        }
    }

    pub async fn authenticate(&self, digest: &[u8; 32]) -> Result<Scope, InboxError> {
        self.repository.authenticate(digest).await
    }

    pub async fn claim(
        &self,
        digest: &[u8; 32],
        principal: Scope,
        body: &Value,
    ) -> Result<Cursor, InboxError> {
        if body.as_object().is_none_or(|fields| fields.len() != 3) {
            return Err(InboxError::Invalid);
        }
        if Scope::parse(body)? != principal {
            return Err(InboxError::Unauthorized);
        }
        self.repository.claim(digest, principal).await
    }

    pub async fn commit(
        &self,
        digest: &[u8; 32],
        principal: Scope,
        body: &Value,
    ) -> Result<Cursor, InboxError> {
        if body.as_object().is_none_or(|fields| fields.len() != 6) {
            return Err(InboxError::Invalid);
        }
        let cursor = Cursor::parse(body)?;
        if cursor.scope != principal {
            return Err(InboxError::Unauthorized);
        }
        let updates = body["updates"].as_array().ok_or(InboxError::Invalid)?;
        if updates.len() > MAX_UPDATES {
            return Err(InboxError::Invalid);
        }
        let mut ids = Vec::with_capacity(updates.len());
        let mut envelopes = Vec::with_capacity(updates.len());
        let mut next = cursor.offset;
        let mut remaining = MAX_BATCH;
        for update in updates {
            let (id, validated) = validated_event(principal, update)?;
            if id < next {
                return Err(InboxError::Invalid);
            }
            next = id + 1;
            let payload =
                Zeroizing::new(serde_json::to_vec(&validated).map_err(|_| InboxError::Invalid)?);
            let envelope = self.key.seal(principal, id, &payload)?;
            if envelope.len() > remaining {
                return Err(InboxError::Invalid);
            }
            remaining -= envelope.len();
            ids.push(id);
            envelopes.push(envelope);
        }
        self.repository
            .commit(digest, cursor, &ids, &envelopes)
            .await
    }
}
