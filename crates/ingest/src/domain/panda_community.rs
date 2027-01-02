//! Restrictive first consumer. Never derive enrollment or a grant from an update.
use crate::domain::panda_inbox::{InboxError, Scope};
use serde_json::Value;

pub const MAX_PENDING_PAGE: i64 = 32;
const MAX_ID: i64 = 9_007_199_254_740_991;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Action {
    Diagnostic,
    InvalidateMembership(i64),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Consumption {
    Diagnostic,
    Invalidated,
    Ignored,
    Missing,
    Unsupported,
}

pub(crate) fn check_scope(scope: Scope) -> Result<(), InboxError> {
    if scope.profile != "promo" || Scope::new(scope.bot_id, scope.profile, scope.stage)? != scope {
        return Err(InboxError::Unauthorized);
    }
    Ok(())
}

pub(crate) fn classify(scope: Scope, id: i64, event: &Value) -> Result<Option<Action>, InboxError> {
    check_scope(scope)?;
    if !(0..MAX_ID).contains(&id) || event["update_id"].as_i64() != Some(id) {
        return Err(InboxError::Invalid);
    }
    if event.as_object().is_none_or(|fields| fields.len() != 2) {
        return Ok(None);
    }
    if event["panda_unhandled"].as_bool() == Some(true) {
        return Ok(Some(Action::Diagnostic));
    }
    let member = &event["my_chat_member"];
    let Some(chat) = member["chat"]["id"].as_i64() else {
        return Ok(None);
    };
    if !(-MAX_ID..=-1).contains(&chat)
        || !matches!(
            member["chat"]["type"].as_str(),
            Some("group" | "supergroup" | "channel")
        )
        || !member["date"].as_i64().is_some_and(|date| date > 0)
    {
        return Ok(None);
    }
    for field in ["old_chat_member", "new_chat_member"] {
        let user = &member[field]["user"];
        if user["id"].as_i64() != Some(scope.bot_id)
            || user["is_bot"].as_bool() != Some(true)
            || member[field]["status"].as_str().is_none()
        {
            return Ok(None);
        }
    }
    Ok(Some(Action::InvalidateMembership(chat)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn scope() -> Scope {
        Scope::new(7, "promo", "test").unwrap()
    }

    fn membership() -> Value {
        json!({
            "update_id": 8,
            "my_chat_member": {
                "chat": {"id": -42, "type": "supergroup"},
                "date": 17,
                "old_chat_member": {"user": {"id": 7, "is_bot": true}, "status": "administrator"},
                "new_chat_member": {"user": {"id": 7, "is_bot": true}, "status": "left"}
            }
        })
    }

    #[test]
    fn only_exact_bot_membership_invalidates_even_if_promoted() {
        let mut event = membership();
        assert_eq!(
            classify(scope(), 8, &event),
            Ok(Some(Action::InvalidateMembership(-42)))
        );
        event["my_chat_member"]["new_chat_member"]["status"] = json!("administrator");
        assert_eq!(
            classify(scope(), 8, &event),
            Ok(Some(Action::InvalidateMembership(-42)))
        );
        event["my_chat_member"]["new_chat_member"]["user"]["id"] = json!(9);
        assert_eq!(classify(scope(), 8, &event), Ok(None));
        assert_eq!(classify(scope(), 9, &event), Err(InboxError::Invalid));
    }

    #[test]
    fn nonpromo_and_private_or_malformed_membership_cannot_apply() {
        let mut event = membership();
        assert_eq!(
            classify(Scope::new(7, "admin", "test").unwrap(), 8, &event),
            Err(InboxError::Unauthorized)
        );
        event["my_chat_member"]["chat"]["type"] = json!("private");
        assert_eq!(classify(scope(), 8, &event), Ok(None));
        event = membership();
        event["my_chat_member"]["old_chat_member"]["user"]["is_bot"] = json!(false);
        assert_eq!(classify(scope(), 8, &event), Ok(None));
    }

    #[test]
    fn only_exact_diagnostic_is_discardable_other_business_events_remain() {
        assert_eq!(
            classify(scope(), 8, &json!({"update_id":8,"panda_unhandled":true})),
            Ok(Some(Action::Diagnostic))
        );
        for event in [
            json!({"update_id":8,"panda_unhandled":true,"message":{}}),
            json!({"update_id":8,"panda_unhandled":false}),
            json!({"update_id":8,"poll":{}}),
            json!({"update_id":8,"message":{}}),
            json!({"update_id":8,"chat_member":{}}),
        ] {
            assert_eq!(classify(scope(), 8, &event), Ok(None));
        }
    }
}
