//! Explicit opt-in. Never log key bytes or parse them on request paths.
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use std::env::VarError;
use tor_recommendations::domain::flow_engine::witness::{Key, Keyring};

fn key(value: &str) -> Option<Key> {
    let (id, encoded) = value.split_once(':')?;
    if encoded.len() != 43 {
        return None;
    }
    let bytes = URL_SAFE_NO_PAD.decode(encoded).ok()?;
    if URL_SAFE_NO_PAD.encode(&bytes) != encoded {
        return None;
    }
    Key::new(id.parse().ok()?, bytes.try_into().ok()?)
}

fn settings(active: &str, previous: Option<&str>) -> Option<Keyring> {
    let previous = match previous {
        Some(value) => Some(key(value)?),
        None => None,
    };
    Keyring::new(key(active)?, previous)
}

pub(super) fn from_env() -> Result<Option<Keyring>, ()> {
    if std::env::var("TOR_FLOW_COMPACT_SHADOW_ENABLED").as_deref() != Ok("1") {
        return Ok(None);
    }
    let active = std::env::var("TOR_FLOW_COMPACT_ACTIVE_KEY").map_err(|_| ())?;
    let previous = match std::env::var("TOR_FLOW_COMPACT_PREVIOUS_KEY") {
        Ok(value) => Some(value),
        Err(VarError::NotPresent) => None,
        Err(_) => return Err(()),
    };
    settings(&active, previous.as_deref()).map(Some).ok_or(())
}

// V3 is independent of the V1/V2 shadow experiment. Respect configured
// rotation. A malformed configured secret must not select a fallback key.
pub(super) fn reading_keys() -> Option<Keyring> {
    let active = std::env::var("TOR_FLOW_COMPACT_ACTIVE_KEY").unwrap_or_default();
    let previous = std::env::var("TOR_FLOW_COMPACT_PREVIOUS_KEY").ok();
    if active.is_empty() && previous.is_none() {
        Keyring::for_reading_epoch()
    } else {
        settings(&active, previous.as_deref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_missing_bad_zero_and_duplicate_keys() {
        let active = format!("7:{}", URL_SAFE_NO_PAD.encode([7; 32]));
        let previous = format!("6:{}", URL_SAFE_NO_PAD.encode([6; 32]));
        assert!(settings(&active, Some(&previous)).is_some());
        assert!(settings(&active, None).is_some());
        assert!(settings(&active, Some(&active)).is_none());
        assert!(settings(&active, Some("")).is_none());
        assert!(settings("", None).is_none());
        assert!(settings("7:bad", None).is_none());
        let zero = format!("7:{}", URL_SAFE_NO_PAD.encode([0; 32]));
        assert!(settings(&zero, None).is_none());
    }
}
