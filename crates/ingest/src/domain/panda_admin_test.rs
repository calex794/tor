//! Test-only administrative settings and staging; no transport or SQL.
use super::panda_inbox::InboxError;

pub const TEST_TEXT: &str = "Panda Admin: тестовое уведомление TOR.";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Target {
    bot: i64,
    chat: i64,
}

impl Target {
    pub fn new(bot: i64, chat: i64) -> Result<Self, InboxError> {
        if !(1..=9_007_199_254_740_991).contains(&bot)
            || !(1..=9_007_199_254_740_991).contains(&chat)
        {
            return Err(InboxError::Invalid);
        }
        Ok(Self { bot, chat })
    }

    pub fn bot(self) -> i64 {
        self.bot
    }

    pub fn chat(self) -> i64 {
        self.chat
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Revisions {
    pub binding: i64,
    pub channel: i64,
    pub category: i64,
}

impl Revisions {
    pub fn valid(self) -> bool {
        self.binding > 0 && self.channel >= 0 && self.category >= 0
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Mode {
    Off,
    Immediate,
    Digest,
}

impl Mode {
    pub fn parse(value: &str) -> Result<Self, InboxError> {
        match value {
            "off" => Ok(Self::Off),
            "immediate" => Ok(Self::Immediate),
            "digest" => Ok(Self::Digest),
            _ => Err(InboxError::Unavailable),
        }
    }

    pub fn value(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Immediate => "immediate",
            Self::Digest => "digest",
        }
    }
}

#[derive(Clone, Debug)]
pub struct View {
    pub revisions: Revisions,
    pub ready: bool,
    pub paused: bool,
    pub mode: Mode,
    pub latest: Option<String>,
    pub request: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action<'a> {
    Enable,
    Pause,
    Revoke,
    Enqueue(&'a str),
}

pub fn valid_request_id(value: &str) -> bool {
    value.len() == 36
        && value != "00000000-0000-0000-0000-000000000000"
        && value.bytes().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
}
