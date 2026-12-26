//! S050/S051: support identity never shares a private-message or comment ACL.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Requester {
    Guest([u8; 32]),
    User { id: i64, guest: Option<[u8; 32]> },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SupportError {
    Invalid,
    NotFound,
    Denied,
    Conflict,
    Unavailable,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Chat {
    pub id: i64,
    pub requester_id: Option<i64>,
    pub guest_alias: String,
    pub last_message_id: Option<i64>,
    pub last_message_preview: String,
    pub unread: bool,
    pub is_closed: bool,
    pub status_revision: i64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Message {
    pub id: i64,
    pub sender_kind: String,
    pub body: String,
    pub created_at: String,
}

pub struct MessagePage {
    pub chat: Chat,
    pub messages: Vec<Message>,
    pub has_more: bool,
}

/// Minimum for requester messages, not short operator replies.
pub const REQUESTER_MIN_VISIBLE: usize = 50;

fn visible_symbol(c: char) -> bool {
    !c.is_whitespace()
        && !c.is_control()
        && !matches!(
            c,
            '\u{00ad}'
                | '\u{034f}'
                | '\u{061c}'
                | '\u{115f}'..='\u{1160}'
                | '\u{17b4}'..='\u{17b5}'
                | '\u{180b}'..='\u{180f}'
                | '\u{200b}'..='\u{200f}'
                | '\u{202a}'..='\u{202e}'
                | '\u{2060}'..='\u{206f}'
                | '\u{2800}'
                | '\u{3164}'
                | '\u{fe00}'..='\u{fe0f}'
                | '\u{feff}'
                | '\u{ffa0}'
                | '\u{1bca0}'..='\u{1bca3}'
                | '\u{1d173}'..='\u{1d17a}'
                | '\u{e0000}'..='\u{e0fff}'
        )
}

pub fn clean_requester_body(body: &str) -> Result<String, SupportError> {
    let body = clean_body(body)?;
    if body.chars().filter(|c| visible_symbol(*c)).count() < REQUESTER_MIN_VISIBLE {
        return Err(SupportError::Invalid);
    }
    Ok(body)
}

impl MessagePage {
    /// A zero ID is a transient empty composer, never a database record.
    /// Existing chats with an empty *page* of history are not drafts.
    pub fn is_draft(&self) -> bool {
        self.chat.id == 0
    }
}

pub fn clean_body(body: &str) -> Result<String, SupportError> {
    let body = body.replace("\r\n", "\n").replace('\r', "\n");
    let body = body.trim();
    if body.is_empty() || body.chars().count() > 4000 || body.contains('\0') {
        return Err(SupportError::Invalid);
    }
    Ok(body.to_owned())
}

/// The legacy HTML key is optional, trimmed and bounded to 128 Unicode chars.
pub fn client_key(key: Option<&str>) -> Option<String> {
    key.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().take(128).collect())
}

pub fn validate_requester(who: &Requester) -> Result<(), SupportError> {
    if matches!(who, Requester::User { id, .. } if *id <= 0) {
        return Err(SupportError::Invalid);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn requester_minimum_counts_visible_unicode_and_cannot_be_padded() {
        for body in [
            String::new(),
            " ".repeat(100),
            "я".repeat(49),
            format!("а{}б", " ".repeat(100)),
            format!("а{}б", "\u{200b}".repeat(100)),
            "\u{2800}".repeat(100),
        ] {
            assert_eq!(clean_requester_body(&body), Err(SupportError::Invalid));
        }
        let exact = "я".repeat(50);
        assert_eq!(clean_requester_body(&exact).unwrap(), exact);
        assert!(clean_requester_body(&"🐼".repeat(4000)).is_ok());
        assert_eq!(
            clean_requester_body(&"🐼".repeat(4001)),
            Err(SupportError::Invalid)
        );
        assert_eq!(clean_body("Да").unwrap(), "Да");
    }

    #[test]
    fn e_11_support_message_limits_count_unicode_and_preserve_plain_text() {
        assert_eq!(clean_body(" \r\nтекст\r🐼 ").unwrap(), "текст\n🐼");
        assert!(clean_body(&"🐼".repeat(4000)).is_ok());
        assert_eq!(clean_body(&"🐼".repeat(4001)), Err(SupportError::Invalid));
        assert_eq!(clean_body(" \n "), Err(SupportError::Invalid));
        assert_eq!(clean_body("a\0b"), Err(SupportError::Invalid));
        assert_eq!(
            client_key(Some(&"я".repeat(129))).unwrap().chars().count(),
            128
        );
    }
}
