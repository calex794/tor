//! Experimental compact collector envelope. Parsing is not authorization.
//! Versions 1 (card events) and 2 (page heartbeat) remain independent.
use super::{FRAME_BYTES, ReadingFrame, grant::Tag};

pub const VERSION: u8 = 3;
pub const ENVELOPE_BYTES: usize = 1 + 32 + FRAME_BYTES;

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

#[cfg(test)]
mod tests {
    use super::*;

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
