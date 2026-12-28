//! Page-local foreground claims. No identity, card event, or access authority.
pub const VERSION: u8 = 2;
pub const FRAME_BYTES: usize = 34;
pub const SLOT_MS: i64 = 30_000;
// The last interval finishes at expiry. Never extend the witness for telemetry.
pub const MAX_SLOT: u8 = 29;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Heartbeat {
    pub slot: u8,
    pub tag: [u8; 32],
}

pub fn decode(bytes: &[u8]) -> Option<Heartbeat> {
    if bytes.len() != FRAME_BYTES || bytes[0] != VERSION {
        return None;
    }
    let slot = bytes[1];
    slot_bit(slot)?;
    Some(Heartbeat {
        slot,
        tag: bytes[2..].try_into().ok()?,
    })
}

pub fn slot_bit(slot: u8) -> Option<i32> {
    (1..=MAX_SLOT).contains(&slot).then(|| 1_i32 << (slot - 1))
}

pub fn in_window(slot: u8, issued: i64, expires: i64, now: i64) -> bool {
    if slot_bit(slot).is_none() {
        return false;
    }
    let Some(elapsed) = now.checked_sub(issued) else {
        return false;
    };
    let start = i64::from(slot) * SLOT_MS;
    now < expires && (start..start + SLOT_MS).contains(&elapsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_slot_windows_and_canonical_frame() {
        let issued = 1_000_000;
        let expires = issued + 900_000;
        for slot in 1..=MAX_SLOT {
            let at = issued + i64::from(slot) * SLOT_MS;
            assert!(!in_window(slot, issued, expires, at - 1));
            assert!(in_window(slot, issued, expires, at));
            assert!(in_window(slot, issued, expires, at + SLOT_MS - 1));
            assert!(!in_window(slot, issued, expires, at + SLOT_MS));
        }
        let mut bytes = [7_u8; FRAME_BYTES];
        bytes[0] = VERSION;
        bytes[1] = MAX_SLOT;
        assert_eq!(decode(&bytes).unwrap().tag, [7; 32]);
        assert!(decode(&bytes[..FRAME_BYTES - 1]).is_none());
        for slot in [0, 30, 255] {
            bytes[1] = slot;
            assert!(decode(&bytes).is_none());
            assert!(!in_window(slot, issued, expires, expires));
        }
        assert!(!in_window(1, i64::MIN, i64::MAX, i64::MAX));
    }
}
