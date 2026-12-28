//! Account-owned view of the bounded security timeline, without tokens or private IPs.
//! Storage validates the live session and account before returning these events.

pub struct SecurityEvent {
    pub event_kind: String,
    pub occurred_utc: String,
    pub browser_family: Option<String>,
    pub revoked_count: Option<i64>,
}
