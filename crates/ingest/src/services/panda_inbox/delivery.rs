//! Only TOR may produce the test text and authorize its destination.
use super::PandaInbox;
use crate::domain::{
    panda_delivery::{positive, response, validate_request, Lease, Operation, Receipt},
    panda_inbox::{InboxError, Scope},
};
use serde_json::{json, Value};

const TEST_TEXT: &str = "Panda Admin: тестовое уведомление TOR.";

impl PandaInbox {
    pub async fn delivery(
        &self,
        digest: &[u8; 32],
        principal: Scope,
        operation: Operation,
        body: &Value,
    ) -> Result<Value, InboxError> {
        validate_request(principal, operation, body)?;
        if operation == Operation::Claim {
            let lease = self.repository.claim_delivery(digest, principal).await?;
            return Ok(response(principal, lease));
        }
        let lease = Lease::parse(&body["lease"])?;
        let mut reply = response(principal, Some(lease));
        match operation {
            Operation::Begin => {
                let (attempt, destination) = self
                    .repository
                    .begin_delivery(digest, principal, lease)
                    .await?;
                reply["attempt"] = json!(attempt);
                reply["destination"] = json!(destination);
                reply["text"] = json!(TEST_TEXT);
            }
            Operation::Record => {
                let attempt = positive(&body["attempt"])?;
                let receipt = Receipt::parse(&body["outcome"])?;
                let moved_tag = if let Receipt::Moved(destination) = receipt {
                    Some(self.key.moved_tag(principal, lease, attempt, destination)?)
                } else {
                    None
                };
                self.repository
                    .record_delivery(digest, principal, lease, attempt, receipt, moved_tag)
                    .await?;
                reply["attempt"] = json!(attempt);
                reply["outcome"] = body["outcome"].clone();
                reply["recorded"] = json!(true);
            }
            Operation::Claim => return Err(InboxError::Invalid),
        }
        Ok(reply)
    }
}
