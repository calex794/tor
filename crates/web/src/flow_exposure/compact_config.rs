//! Explicit opt-in. Never log key bytes or parse them on request paths.
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use std::env::VarError;
use tor_recommendations::domain::flow_engine::{
    audience::AccountReachKey,
    witness::{Key, Keyring},
};

fn material(value: &str) -> Option<(u32, [u8; 32])> {
    let (id, encoded) = value.split_once(':')?;
    if encoded.len() != 43 {
        return None;
    }
    let bytes = URL_SAFE_NO_PAD.decode(encoded).ok()?;
    if URL_SAFE_NO_PAD.encode(&bytes) != encoded {
        return None;
    }
    Some((id.parse().ok()?, bytes.try_into().ok()?))
}

fn key(value: &str) -> Option<Key> {
    let (version, secret) = material(value)?;
    Key::new(version, secret)
}

fn separate_key(value: &str, active: &str, previous: Option<&str>) -> Option<AccountReachKey> {
    let (version, secret) = material(value)?;
    for witness in [Some(active), previous].into_iter().flatten() {
        if material(witness)?.1 == secret {
            return None;
        }
    }
    AccountReachKey::new(version, secret)
}

pub(super) fn reach_key() -> Option<AccountReachKey> {
    if std::env::var("TOR_FLOW_REACH_ENABLED").as_deref() != Ok("1") {
        return None;
    }
    separate_key(
        &std::env::var("TOR_FLOW_REACH_ACTIVE_KEY").ok()?,
        &std::env::var("TOR_FLOW_COMPACT_ACTIVE_KEY").ok()?,
        std::env::var("TOR_FLOW_COMPACT_PREVIOUS_KEY")
            .ok()
            .as_deref(),
    )
}

fn settings(active: &str, previous: Option<&str>) -> Option<Keyring> {
    let previous = match previous {
        Some(value) => Some(key(value)?),
        None => None,
    };
    Keyring::new(key(active)?, previous)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Mode {
    Legacy,
    Shadow,
    Compact,
}

fn select_mode(value: Option<&str>, old_shadow: bool) -> Result<Mode, ()> {
    match value {
        Some("legacy") => Ok(Mode::Legacy),
        Some("shadow") => Ok(Mode::Shadow),
        Some("compact") => Ok(Mode::Compact),
        None if old_shadow => Ok(Mode::Shadow),
        None => Ok(Mode::Legacy),
        _ => Err(()),
    }
}

pub(super) fn mode_from_env() -> Result<Mode, ()> {
    let value = match std::env::var("TOR_FLOW_MODE") {
        Ok(value) => Some(value),
        Err(VarError::NotPresent) => None,
        Err(_) => return Err(()),
    };
    select_mode(
        value.as_deref(),
        std::env::var("TOR_FLOW_COMPACT_SHADOW_ENABLED").as_deref() == Ok("1"),
    )
}

pub(super) fn from_env(mode: Mode) -> Result<Option<Keyring>, ()> {
    if mode == Mode::Legacy {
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
    fn reach_secret_must_differ_from_both_witness_keys() {
        let reach = format!("3:{}", URL_SAFE_NO_PAD.encode([3; 32]));
        let active = format!("1:{}", URL_SAFE_NO_PAD.encode([1; 32]));
        let reused = format!("2:{}", URL_SAFE_NO_PAD.encode([3; 32]));
        assert!(separate_key(&reach, &active, None).is_some());
        assert!(separate_key(&reach, &reused, None).is_none());
        assert!(separate_key(&reach, &active, Some(&reused)).is_none());
        assert!(separate_key("", &active, None).is_none());
    }

    #[test]
    fn explicit_mode_overrides_old_shadow_switch_and_rejects_unknown() {
        assert_eq!(select_mode(None, false), Ok(Mode::Legacy));
        assert_eq!(select_mode(None, true), Ok(Mode::Shadow));
        assert_eq!(select_mode(Some("legacy"), true), Ok(Mode::Legacy));
        assert_eq!(select_mode(Some("compact"), false), Ok(Mode::Compact));
        assert_eq!(select_mode(Some("shadow"), false), Ok(Mode::Shadow));
        assert_eq!(select_mode(Some("typo"), true), Err(()));
    }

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
