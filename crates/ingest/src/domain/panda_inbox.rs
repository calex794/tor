//! CORE-002/008. Typed scope and bounded input, independent of transport and SQL.
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

pub const MAX_BATCH: usize = 8 * 1024 * 1024;
pub const MAX_HTTP_BODY: usize = MAX_BATCH + 16 * 1024;
pub const MAX_UPDATES: usize = 50;
const JS_MAX_ID: i64 = 9_007_199_254_740_991;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InboxError {
    Unauthorized,
    Conflict,
    Invalid,
    Unavailable,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Scope {
    pub bot_id: i64,
    pub profile: &'static str,
    pub stage: &'static str,
}

impl Scope {
    pub fn new(bot_id: i64, profile: &str, stage: &str) -> Result<Self, InboxError> {
        if !(1..=JS_MAX_ID).contains(&bot_id) {
            return Err(InboxError::Invalid);
        }
        let profile = match profile {
            "admin" => "admin",
            "tor" => "tor",
            "promo" => "promo",
            _ => return Err(InboxError::Invalid),
        };
        let stage = match stage {
            "test" => "test",
            "production" => "production",
            _ => return Err(InboxError::Invalid),
        };
        Ok(Self {
            bot_id,
            profile,
            stage,
        })
    }

    pub fn parse(body: &Value) -> Result<Self, InboxError> {
        Self::new(
            body["bot_id"].as_i64().ok_or(InboxError::Invalid)?,
            body["profile"].as_str().ok_or(InboxError::Invalid)?,
            body["stage"].as_str().ok_or(InboxError::Invalid)?,
        )
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Cursor {
    pub scope: Scope,
    pub generation: i64,
    pub offset: i64,
}

impl Cursor {
    pub fn parse(body: &Value) -> Result<Self, InboxError> {
        let generation = body["generation"].as_i64().ok_or(InboxError::Invalid)?;
        let offset = body["offset"].as_i64().ok_or(InboxError::Invalid)?;
        if generation <= 0 || !(0..=JS_MAX_ID).contains(&offset) {
            return Err(InboxError::Invalid);
        }
        Ok(Self {
            scope: Scope::parse(body)?,
            generation,
            offset,
        })
    }

    pub fn json(self) -> Value {
        json!({
            "bot_id": self.scope.bot_id,
            "profile": self.scope.profile,
            "stage": self.scope.stage,
            "generation": self.generation,
            "offset": self.offset,
        })
    }
}

/// Same SHA-256 digest pattern as accounts/services/security.rs. Require
/// operator-generated high entropy credentials, never human passwords.
pub fn credential_digest(value: &str) -> Result<[u8; 32], InboxError> {
    if !(32..=256).contains(&value.len())
        || !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err(InboxError::Unauthorized);
    }
    Ok(Sha256::digest(value.as_bytes()).into())
}

/// Validate shape and allowlisted event family, without making any business
/// authorization decision. Unknown or foreign families become minimal
/// diagnostic markers so a Telegram update cannot permanently poison polling.
pub fn validated_event(scope: Scope, event: &Value) -> Result<(i64, Value), InboxError> {
    let fields = event.as_object().ok_or(InboxError::Invalid)?;
    let id = event["update_id"].as_i64().ok_or(InboxError::Invalid)?;
    if !(0..JS_MAX_ID).contains(&id) {
        return Err(InboxError::Invalid);
    }
    let kind = fields.iter().find(|(name, _)| name.as_str() != "update_id");
    let allowed = kind.is_some_and(|(name, body)| {
        fields.len() == 2
            && body.is_object()
            && (matches!(
                name.as_str(),
                "message" | "callback_query" | "my_chat_member"
            ) || (scope.profile == "promo"
                && matches!(
                    name.as_str(),
                    "chat_join_request"
                        | "chat_member"
                        | "poll"
                        | "poll_answer"
                        | "channel_post"
                        | "edited_message"
                        | "edited_channel_post"
                )))
    });
    let payload = if allowed {
        event.clone()
    } else {
        json!({"update_id": id, "panda_unhandled": true})
    };
    Ok((id, payload))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn anonymous_poll_aggregate_is_retained_only_for_promo() {
        let event = json!({
            "update_id": 8,
            "poll": {
                "id": "fixture-poll",
                "question": "Book?",
                "options": [
                    {"text": "One", "voter_count": 2},
                    {"text": "Two", "voter_count": 3}
                ],
                "total_voter_count": 5,
                "is_closed": true,
                "is_anonymous": true,
                "type": "regular",
                "allows_multiple_answers": false
            }
        });
        let promo = Scope::new(1, "promo", "test").unwrap();
        assert_eq!(validated_event(promo, &event).unwrap(), (8, event.clone()));
        for profile in ["admin", "tor"] {
            let scope = Scope::new(1, profile, "test").unwrap();
            assert_eq!(
                validated_event(scope, &event).unwrap(),
                (8, json!({"update_id": 8, "panda_unhandled": true}))
            );
        }
        let malformed = json!({"update_id": 8, "poll": "invalid"});
        assert_eq!(
            validated_event(promo, &malformed).unwrap(),
            (8, json!({"update_id": 8, "panda_unhandled": true}))
        );
    }

    #[test]
    fn foreign_and_unknown_events_are_redacted_not_executed() {
        let scope = Scope::new(1, "admin", "test").unwrap();
        for event in [
            json!({"update_id": 8, "chat_join_request": {"text": "private"}}),
            json!({"update_id": 8, "future_event": {"text": "private"}}),
            json!({"update_id": 8, "message": "invalid"}),
        ] {
            assert_eq!(
                validated_event(scope, &event).unwrap(),
                (8, json!({"update_id": 8, "panda_unhandled": true}))
            );
        }
        let event = json!({"update_id": 9, "message": {"text": "fixture"}});
        assert_eq!(validated_event(scope, &event).unwrap(), (9, event));
        assert!(validated_event(scope, &json!({"message": {}})).is_err());
    }
}
