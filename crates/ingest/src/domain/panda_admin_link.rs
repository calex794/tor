//! F56 test-only private message grammar. No command grants account authority.
use super::{
    panda_admin_test::Target,
    panda_inbox::{credential_digest, InboxError, Scope},
};
use serde_json::Value;

pub const MAX_PENDING_LINK_PAGE: i64 = 32;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LinkConsumption {
    Attached,
    Confirmed,
    Ignored,
    Missing,
    Unsupported,
}

#[derive(Clone, Copy)]
pub(crate) enum Kind {
    Attach,
    Confirm,
}

impl Kind {
    pub(crate) fn value(self) -> &'static str {
        match self {
            Self::Attach => "attach",
            Self::Confirm => "confirm",
        }
    }
}

// Intentionally no Debug: the token digest is not a log field.
pub(crate) struct LinkEvent {
    pub kind: Kind,
    pub digest: [u8; 32],
    pub date: i64,
}

pub(crate) fn scope(target: Target) -> Scope {
    Scope {
        bot_id: target.bot(),
        profile: "admin",
        stage: "test",
    }
}

pub(crate) fn classify(
    target: Target,
    id: i64,
    event: &Value,
) -> Result<Option<LinkEvent>, InboxError> {
    if !(0..9_007_199_254_740_991).contains(&id) || event["update_id"].as_i64() != Some(id) {
        return Err(InboxError::Invalid);
    }
    if event.as_object().is_none_or(|fields| fields.len() != 2) {
        return Ok(None);
    }
    let message = &event["message"];
    if message["chat"]["type"].as_str() != Some("private")
        || message["chat"]["id"].as_i64() != Some(target.chat())
        || message["from"]["id"].as_i64() != Some(target.chat())
        || message["from"]["is_bot"].as_bool() != Some(false)
        || !message["message_id"].as_i64().is_some_and(|id| id > 0)
        || [
            "sender_chat",
            "forward_origin",
            "forward_from",
            "forward_from_chat",
            "forward_date",
            "is_automatic_forward",
            "via_bot",
        ]
        .iter()
        .any(|field| message.get(field).is_some())
    {
        return Ok(None);
    }
    let Some(date) = message["date"].as_i64().filter(|date| *date > 0) else {
        return Ok(None);
    };
    let Some(text) = message["text"].as_str() else {
        return Ok(None);
    };
    // Two explicit private actions; opening a link does not confirm it.
    // These are a provisional isolated test grammar, not public commands.
    let (kind, token) = if let Some(token) = text.strip_prefix("/start panda_link_") {
        (Kind::Attach, token)
    } else if let Some(token) = text.strip_prefix("/confirm_link ") {
        (Kind::Confirm, token)
    } else {
        return Ok(None);
    };
    if token.len() != 43 {
        return Ok(None);
    }
    let Ok(digest) = credential_digest(token) else {
        return Ok(None);
    };
    Ok(Some(LinkEvent { kind, digest, date }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn event(text: &str) -> Value {
        json!({
            "update_id": 7,
            "message": {
                "message_id": 8, "date": 17,
                "chat": {"id": 42, "type": "private"},
                "from": {"id": 42, "is_bot": false},
                "text": text
            }
        })
    }

    #[test]
    fn only_two_exact_commands_from_the_configured_private_human() {
        let target = Target::new(1, 42).unwrap();
        let token = "a".repeat(43);
        for (prefix, kind) in [
            ("/start panda_link_", "attach"),
            ("/confirm_link ", "confirm"),
        ] {
            let update = event(&format!("{prefix}{token}"));
            let parsed = classify(target, 7, &update).unwrap().unwrap();
            assert_eq!(parsed.kind.value(), kind);
            assert_eq!(parsed.digest, credential_digest(&token).unwrap());
            assert_eq!(parsed.date, 17);
            assert!(classify(target, 8, &update).is_err());
        }
        for text in [
            "/start".to_owned(),
            format!("/start {token}"),
            format!("/start@OtherBot panda_link_{token}"),
            format!("/confirm_link {token} "),
            format!("/confirm_link {token}\n"),
            format!("/confirm_link {}!", "a".repeat(42)),
        ] {
            assert!(classify(target, 7, &event(&text)).unwrap().is_none());
        }
    }

    #[test]
    fn groups_forwards_bot_actors_and_foreign_private_accounts_are_not_consumed() {
        let target = Target::new(1, 42).unwrap();
        let original = event(&format!("/confirm_link {}", "a".repeat(43)));
        for (field, value) in [
            ("forward_origin", json!({"type": "user"})),
            ("sender_chat", json!({"id": 42})),
            ("via_bot", json!({"id": 1})),
            ("from", json!({"id": 42, "is_bot": true})),
            ("from", json!({"id": 43, "is_bot": false})),
            ("chat", json!({"id": 42, "type": "group"})),
            ("chat", json!({"id": 43, "type": "private"})),
            ("date", json!(0)),
            ("message_id", json!(0)),
        ] {
            let mut update = original.clone();
            update["message"][field] = value;
            assert!(classify(target, 7, &update).unwrap().is_none());
        }
        assert!(classify(Target::new(1, 43).unwrap(), 7, &original)
            .unwrap()
            .is_none());
    }
}
