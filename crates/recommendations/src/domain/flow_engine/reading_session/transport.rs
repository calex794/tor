//! Experimental compact collector envelope. Parsing is not authorization.
//! Versions 1 (card events) and 2 (page heartbeat) remain independent.
use super::{grant::Tag, ReadingFrame, FRAME_BYTES};

pub const VERSION: u8 = 3;
pub const ENVELOPE_BYTES: usize = 1 + 32 + FRAME_BYTES;
// 11 * 52 = 572, below the existing 596-byte compact ingress limit.
pub const MAX_HTTP_BATCH: usize = 11;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SignedFrame {
    pub tag: Tag,
    pub frame: ReadingFrame,
}

impl SignedFrame {
    pub fn encode(self) -> [u8; ENVELOPE_BYTES] {
        let mut bytes = [0; ENVELOPE_BYTES];
        bytes[0] = VERSION;
        bytes[1..33].copy_from_slice(&self.tag);
        bytes[33..].copy_from_slice(&self.frame.encode());
        bytes
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != ENVELOPE_BYTES || bytes[0] != VERSION {
            return None;
        }
        Some(Self {
            tag: bytes[1..33].try_into().ok()?,
            frame: ReadingFrame::decode(&bytes[33..])?,
        })
    }
}

/// Decode a bounded concatenation of canonical envelopes. Reject the entire
/// body if any envelope is malformed, truncated or from a different version.
pub fn decode_batch(bytes: &[u8]) -> Option<Vec<SignedFrame>> {
    if bytes.is_empty()
        || bytes.len() > MAX_HTTP_BATCH * ENVELOPE_BYTES
        || !bytes.len().is_multiple_of(ENVELOPE_BYTES)
    {
        return None;
    }
    bytes
        .chunks_exact(ENVELOPE_BYTES)
        .map(SignedFrame::decode)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_batch_is_atomic_at_decode() {
        let packet = SignedFrame {
            tag: [165; 32],
            frame: ReadingFrame::new(30, 5, 1, 0x8001).unwrap(),
        };
        let single = packet.encode();
        let full = single.repeat(MAX_HTTP_BATCH);
        assert_eq!(decode_batch(&single), Some(vec![packet]));
        assert_eq!(decode_batch(&full), Some(vec![packet; MAX_HTTP_BATCH]));
        assert!(decode_batch(&[]).is_none());
        assert!(decode_batch(&full[..full.len() - 1]).is_none());
        assert!(decode_batch(&single.repeat(MAX_HTTP_BATCH + 1)).is_none());
        let mut mixed = full;
        mixed[ENVELOPE_BYTES] = 2;
        assert!(decode_batch(&mixed).is_none());
    }

    #[test]
    fn exact_envelope_and_version_isolation() {
        let packet = SignedFrame {
            tag: [165; 32],
            frame: ReadingFrame::new(30, 5, 1, 0x8001).unwrap(),
        };
        let bytes = packet.encode();
        assert_eq!(bytes.len(), 52);
        assert_eq!(bytes[0], 3);
        assert_eq!(&bytes[1..33], &[165; 32]);
        assert_eq!(
            &bytes[33..],
            &[1, 30, 0, 0, 0, 0, 0, 0, 0, 5, 0, 0, 0, 1, 0, 0, 0, 1, 128]
        );
        assert_eq!(SignedFrame::decode(&bytes), Some(packet));
        assert!(SignedFrame::decode(&bytes[..51]).is_none());
        let mut extra = bytes.to_vec();
        extra.push(0);
        assert!(SignedFrame::decode(&extra).is_none());
        for version in [0, 1, 2, 4, 255] {
            let mut bad = bytes;
            bad[0] = version;
            assert!(SignedFrame::decode(&bad).is_none());
        }
        let mut bad = bytes;
        bad[33] = 2;
        assert!(SignedFrame::decode(&bad).is_none());
        assert!(crate::domain::flow_engine::wire::decode(&bytes, 1).is_none());
        assert!(crate::domain::flow_engine::heartbeat::decode(&bytes).is_none());
    }
}
