//! Canonical bounded browser frame. Decoding is not authorization or an ACK.
use sha2::{Digest, Sha256};
use tor_contracts::exposure::{VIEWABLE_DURATION_MS, VIEWABLE_PERCENT};

pub const MAX_FRAME_BYTES: usize = 596;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Frame {
    pub sequence: u16,
    pub tag: [u8; 32],
    pub masks: [u128; 3],
    pub request_digest: [u8; 32],
}

pub fn decode(bytes: &[u8], count: u8) -> Option<Frame> {
    if !(1..=128).contains(&count) || bytes.len() > MAX_FRAME_BYTES {
        return None;
    }
    let n = usize::from(count);
    let width = n.div_ceil(8);
    let header = bytes.get(..36)?;
    let sequence = u16::from_le_bytes([header[2], header[3]]);
    if header[0] != 1 || header[1] != count || !(1..=3 * u16::from(count)).contains(&sequence) {
        return None;
    }
    let mut masks = [0_u128; 3];
    for (kind, mask) in masks.iter_mut().enumerate() {
        let start = 36 + kind * width;
        let mut raw = [0; 16];
        raw[..width].copy_from_slice(bytes.get(start..start + width)?);
        *mask = u128::from_le_bytes(raw);
    }
    let allowed = u128::MAX >> (128 - n);
    if masks.iter().all(|m| *m == 0) || masks.iter().any(|m| *m & !allowed != 0) {
        return None;
    }
    view_claims(bytes, count, masks[1], 900_000)?;
    Some(Frame {
        sequence,
        tag: header[4..36].try_into().ok()?,
        masks,
        request_digest: Sha256::digest(bytes).into(),
    })
}

/// Recheck the already decoded frame against the database admission clock.
/// Only impossible view bits are suppressed; render/click claims keep their
/// independent authority. No duration array or new allocation is needed.
impl Frame {
    pub(crate) fn views_within_age(&self, bytes: &[u8], count: u8, age_ms: i64) -> Option<u128> {
        let age = u64::try_from(age_ms).ok()?;
        view_claims(bytes, count, self.masks[1], age)
    }
}

fn view_claims(bytes: &[u8], count: u8, views: u128, max_ms: u64) -> Option<u128> {
    if !(1..=128).contains(&count) {
        return None;
    }
    let n = usize::from(count);
    if views & !(u128::MAX >> (128 - n)) != 0 {
        return None;
    }
    let mut at = 36 + 3 * n.div_ceil(8);
    let mut admitted = 0;
    for i in 0..n {
        let bit = 1_u128 << i;
        if views & bit == 0 {
            continue;
        }
        let item = bytes.get(at..at + 4)?;
        let percent = u16::from(item[0] & 127);
        let ms = u64::from(u32::from_le_bytes([item[1], item[2], item[3], 0]));
        if item[0] & 128 == 0
            || !(VIEWABLE_PERCENT..=100).contains(&percent)
            || !(VIEWABLE_DURATION_MS..=900_000).contains(&ms)
        {
            return None;
        }
        if ms <= max_ms {
            admitted |= bit;
        }
        at += 4;
    }
    (at == bytes.len()).then_some(admitted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn database_age_filters_individual_views_without_changing_request_digest() {
        let mut bytes = vec![0_u8; 36 + 3 * 9 + 8];
        bytes[..4].copy_from_slice(&[1, 65, 1, 0]);
        // A low ordinal and the highest ordinal of a 65-card frame.
        bytes[45] = 1;
        bytes[53] = 1;
        bytes[63] = 188;
        bytes[64..67].copy_from_slice(&1000_u32.to_le_bytes()[..3]);
        bytes[67] = 188;
        bytes[68..71].copy_from_slice(&900_000_u32.to_le_bytes()[..3]);
        let frame = decode(&bytes, 65).unwrap();
        assert_eq!(frame.masks[1], 1 | (1_u128 << 64));
        assert_eq!(frame.views_within_age(&bytes, 65, 999), Some(0));
        assert_eq!(frame.views_within_age(&bytes, 65, 1000), Some(1));
        assert_eq!(frame.views_within_age(&bytes, 65, 899_999), Some(1));
        assert_eq!(
            frame.views_within_age(&bytes, 65, 900_000),
            Some(frame.masks[1])
        );
        assert_eq!(frame.views_within_age(&bytes, 65, -1), None);
        assert!(decode(&bytes[..70], 65).is_none());
        assert_eq!(
            frame.request_digest,
            decode(&bytes, 65).unwrap().request_digest
        );
    }
}
