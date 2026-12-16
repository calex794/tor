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
    let mut at = 36 + 3 * width;
    for i in 0..n {
        if masks[1] & (1_u128 << i) == 0 {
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
        at += 4;
    }
    if at != bytes.len() {
        return None;
    }
    Some(Frame {
        sequence,
        tag: header[4..36].try_into().ok()?,
        masks,
        request_digest: Sha256::digest(bytes).into(),
    })
}
