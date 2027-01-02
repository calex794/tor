//! CORE-003 wire validation; no database, network or authority decisions.
use crate::domain::panda_inbox::{InboxError, Scope};
use serde_json::{json, Value};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Lease {
    pub intent: i64,
    pub epoch: i64,
    pub binding_revision: i64,
}

impl Lease {
    pub fn parse(value: &Value) -> Result<Self, InboxError> {
        exact_fields(value, &["intent", "epoch", "binding_revision"])?;
        Ok(Self {
            intent: positive(&value["intent"])?,
            epoch: positive(&value["epoch"])?,
            binding_revision: positive(&value["binding_revision"])?,
        })
    }

    pub fn json(self) -> Value {
        json!({
            "intent": self.intent,
            "epoch": self.epoch,
            "binding_revision": self.binding_revision,
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Operation {
    Claim,
    Begin,
    Record,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Receipt {
    Sent(i64),
    RateLimited(i64),
    Moved(i64),
    Blocked,
    Rejected,
    Unknown,
}

impl Receipt {
    pub fn parse(value: &Value) -> Result<Self, InboxError> {
        match value["kind"].as_str() {
            Some("sent") => {
                exact_fields(value, &["kind", "message_id"])?;
                Ok(Self::Sent(positive(&value["message_id"])?))
            }
            Some("rate_limited") => {
                exact_fields(value, &["kind", "retry_after_s"])?;
                Ok(Self::RateLimited(positive(&value["retry_after_s"])?))
            }
            Some("moved") => {
                exact_fields(value, &["kind", "destination"])?;
                let target = value["destination"].as_i64().ok_or(InboxError::Invalid)?;
                if target == 0 || target.unsigned_abs() > 9_007_199_254_740_991 {
                    return Err(InboxError::Invalid);
                }
                Ok(Self::Moved(target))
            }
            Some("blocked" | "rejected" | "unknown") => {
                exact_fields(value, &["kind"])?;
                Ok(match value["kind"].as_str() {
                    Some("blocked") => Self::Blocked,
                    Some("rejected") => Self::Rejected,
                    _ => Self::Unknown,
                })
            }
            _ => Err(InboxError::Invalid),
        }
    }

    pub fn fields(self) -> (&'static str, Option<i64>, Option<i64>) {
        match self {
            Self::Sent(id) => ("sent", Some(id), None),
            Self::RateLimited(delay) => ("rate_limited", None, Some(delay)),
            Self::Moved(_) => ("moved", None, None),
            Self::Blocked => ("blocked", None, None),
            Self::Rejected => ("rejected", None, None),
            Self::Unknown => ("unknown", None, None),
        }
    }
}

pub fn positive(value: &Value) -> Result<i64, InboxError> {
    value
        .as_i64()
        .filter(|number| *number > 0)
        .ok_or(InboxError::Invalid)
}

fn exact_fields(value: &Value, expected: &[&str]) -> Result<(), InboxError> {
    let fields = value.as_object().ok_or(InboxError::Invalid)?;
    if fields.len() != expected.len() || !expected.iter().all(|key| fields.contains_key(*key)) {
        return Err(InboxError::Invalid);
    }
    Ok(())
}

pub fn validate_request(
    scope: Scope,
    operation: Operation,
    body: &Value,
) -> Result<(), InboxError> {
    if Scope::parse(body)? != scope || scope.profile != "admin" || scope.stage != "test" {
        return Err(InboxError::Unauthorized);
    }
    let fields: &[&str] = match operation {
        Operation::Claim => &["bot_id", "profile", "stage"],
        Operation::Begin => &["bot_id", "profile", "stage", "lease"],
        Operation::Record => &["bot_id", "profile", "stage", "lease", "attempt", "outcome"],
    };
    exact_fields(body, fields)
}

pub fn response(scope: Scope, lease: Option<Lease>) -> Value {
    json!({
        "bot_id": scope.bot_id,
        "profile": scope.profile,
        "stage": scope.stage,
        "lease": lease.map(Lease::json),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_shape_and_bounds() {
        let scope = Scope::new(1, "admin", "test").unwrap();
        let lease = json!({"intent": 1, "epoch": 2, "binding_revision": 3});
        assert!(Lease::parse(&lease).is_ok());
        assert!(Lease::parse(&json!({"intent": 0, "epoch": 2, "binding_revision": 3})).is_err());
        assert!(Receipt::parse(&json!({"kind": "moved", "destination": -42})).is_ok());
        assert!(Receipt::parse(&json!({"kind": "moved", "destination": 0})).is_err());
        assert!(
            Receipt::parse(&json!({"kind": "sent", "message_id": 1, "text": "extra"})).is_err()
        );
        let request = json!({"bot_id": 1, "profile": "admin", "stage": "test", "lease": lease});
        assert!(validate_request(scope, Operation::Begin, &request).is_ok());
        assert!(validate_request(scope, Operation::Claim, &request).is_err());
    }
}
