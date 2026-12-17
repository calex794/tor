//! Experimental organic-only marker, independent of durable admission.
use super::{HmacSha256, Key, Keyring, TTL_MS, Tag, manifest};
use crate::domain::flow_engine::wire;
use hmac::Mac;
use rand::{RngCore, rngs::OsRng};
use sha2::{Digest, Sha256};
use tor_contracts::exposure::CardObservation;

const DOMAIN: &[u8] = b"tor.flow.deferred-organic.v1\0";
const VERSION: u8 = 1;
const HEADER: usize = 61;
const TAG_BYTES: usize = 32;
pub const MAX_MARKER_BYTES: usize = HEADER + 2 + 9 * manifest::MAX_CARDS + TAG_BYTES;

#[derive(Debug, PartialEq, Eq)]
pub struct VerifiedMarker {
    pub digest: Tag,
    pub(crate) nonce: Tag,
    pub(crate) key_id: u32,
    pub issued_ms: i64,
    pub expires_ms: i64,
    pub cards: Vec<CardObservation>,
}

pub const MAX_SUBMISSION_BYTES: usize = 2 + MAX_MARKER_BYTES + wire::MAX_FRAME_BYTES;

pub struct AuthenticatedSubmission<'a> {
    marker: VerifiedMarker,
    frame: wire::Frame,
    frame_bytes: &'a [u8],
}

impl<'a> AuthenticatedSubmission<'a> {
    pub fn marker(&self) -> &VerifiedMarker {
        &self.marker
    }

    pub fn frame(&self) -> &wire::Frame {
        &self.frame
    }

    pub fn frame_bytes(&self) -> &'a [u8] {
        self.frame_bytes
    }

    pub fn permits_new_admission_at(&self, now_ms: i64) -> bool {
        (self.marker.issued_ms..self.marker.expires_ms).contains(&now_ms)
    }
}

/// Parse and bind a canonical frame to a signed marker before opening PostgreSQL.
/// Expiry is separate so the repository can read an existing exact receipt;
/// this method never grants a late new admission or changes live book authority.
pub fn authenticate_submission<'a>(
    keys: &Keyring,
    bytes: &'a [u8],
    current_epoch: i64,
) -> Option<AuthenticatedSubmission<'a>> {
    if bytes.len() > MAX_SUBMISSION_BYTES {
        return None;
    }
    let marker_len = usize::from(u16::from_be_bytes(bytes.get(..2)?.try_into().ok()?));
    if marker_len > MAX_MARKER_BYTES {
        return None;
    }
    let marker_bytes = bytes.get(2..2 + marker_len)?;
    let frame_bytes = bytes.get(2 + marker_len..)?;
    let marker = authenticate(keys, marker_bytes, current_epoch)?;
    let frame = wire::decode(frame_bytes, u8::try_from(marker.cards.len()).ok()?)?;
    if frame.tag.as_slice() != marker_bytes.get(marker_len.checked_sub(TAG_BYTES)?..)? {
        return None;
    }
    Some(AuthenticatedSubmission {
        marker,
        frame,
        frame_bytes,
    })
}

fn signature(key: &Key, body: &[u8]) -> Option<HmacSha256> {
    let mut mac = HmacSha256::new_from_slice(&key.bytes).ok()?;
    mac.update(DOMAIN);
    mac.update(body);
    Some(mac)
}

/// Sign trusted organic occurrences without reserving database capacity.
pub fn issue(
    keys: &Keyring,
    epoch: i64,
    issued_ms: i64,
    cards: &[CardObservation],
) -> Option<Vec<u8>> {
    if epoch <= 0 || issued_ms < 0 || cards.iter().any(|card| card.editorial.is_some()) {
        return None;
    }
    let expires_ms = issued_ms.checked_add(TTL_MS)?;
    let cards = manifest::pack(cards).ok()?;
    let mut nonce = [0; 32];
    OsRng.try_fill_bytes(&mut nonce).ok()?;
    let mut body = Vec::with_capacity(HEADER + cards.len() + TAG_BYTES);
    body.push(VERSION);
    body.extend_from_slice(&keys.active.id.to_be_bytes());
    body.extend_from_slice(&epoch.to_be_bytes());
    body.extend_from_slice(&issued_ms.to_be_bytes());
    body.extend_from_slice(&expires_ms.to_be_bytes());
    body.extend_from_slice(&nonce);
    body.extend_from_slice(&cards);
    let tag = signature(&keys.active, &body)?.finalize().into_bytes();
    body.extend_from_slice(&tag);
    Some(body)
}

/// This check is for new admission. It is not book access or proof of a real view.
pub fn verify(
    keys: &Keyring,
    marker: &[u8],
    current_epoch: i64,
    now_ms: i64,
) -> Option<VerifiedMarker> {
    let marker = authenticate(keys, marker, current_epoch)?;
    (marker.issued_ms..marker.expires_ms)
        .contains(&now_ms)
        .then_some(marker)
}

fn authenticate(keys: &Keyring, marker: &[u8], current_epoch: i64) -> Option<VerifiedMarker> {
    if !(HEADER + 2 + 9 + TAG_BYTES..=MAX_MARKER_BYTES).contains(&marker.len()) {
        return None;
    }
    let (body, tag) = marker.split_at(marker.len() - TAG_BYTES);
    if body[0] != VERSION || current_epoch <= 0 {
        return None;
    }
    let key_id = u32::from_be_bytes(body[1..5].try_into().ok()?);
    let key = if key_id == keys.active.id {
        &keys.active
    } else {
        keys.previous.as_ref().filter(|key| key.id == key_id)?
    };
    signature(key, body)?.verify_slice(tag).ok()?;
    let epoch = i64::from_be_bytes(body[5..13].try_into().ok()?);
    let issued_ms = i64::from_be_bytes(body[13..21].try_into().ok()?);
    let expires_ms = i64::from_be_bytes(body[21..29].try_into().ok()?);
    if epoch != current_epoch
        || issued_ms < 0
        || issued_ms.checked_add(TTL_MS)? != expires_ms
    {
        return None;
    }
    let cards = manifest::unpack(&body[HEADER..]).ok()?;
    if cards.iter().any(|card| card.editorial.is_some()) {
        return None;
    }
    Some(VerifiedMarker {
        digest: Sha256::digest(tag).into(),
        nonce: body[29..HEADER].try_into().ok()?,
        key_id,
        issued_ms,
        expires_ms,
        cards,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tor_contracts::exposure::{EditorialPlacement, ExposureSurface, PromotionSlot};

    fn key(id: u32) -> Key {
        Key::new(id, [id as u8; 32]).unwrap()
    }

    fn card(book_id: i64) -> CardObservation {
        CardObservation {
            book_id,
            surface: ExposureSurface::Home,
            editorial: None,
        }
    }

    #[test]
    fn exact_order_bounds_and_stable_digest() {
        let keys = Keyring::new(key(1), None).unwrap();
        let mut cards = vec![card(8); manifest::MAX_CARDS];
        cards[1] = card(9);
        let token = issue(&keys, 3, 1000, &cards).unwrap();
        assert_eq!(token.len(), MAX_MARKER_BYTES);
        let first = verify(&keys, &token, 3, 1000).unwrap();
        assert_eq!(first.cards, cards);
        assert_eq!(verify(&keys, &token, 3, 1001), Some(first));
        cards.push(card(10));
        assert!(issue(&keys, 3, 1000, &cards).is_none());
    }

    #[test]
    fn rejects_tampering_truncation_wrong_epoch_and_time() {
        let keys = Keyring::new(key(1), None).unwrap();
        let token = issue(&keys, 3, 1000, &[card(8)]).unwrap();
        for index in 0..token.len() {
            let mut bad = token.clone();
            bad[index] ^= 1;
            assert!(verify(&keys, &bad, 3, 1000).is_none());
        }
        assert!(verify(&keys, &token[..token.len() - 1], 3, 1000).is_none());
        assert!(verify(&keys, &token, 4, 1000).is_none());
        assert!(verify(&keys, &token, 3, 999).is_none());
        assert!(verify(&keys, &token, 3, 1000 + TTL_MS).is_none());
    }

    #[test]
    fn key_rotation_and_organic_scope() {
        let old_keys = Keyring::new(key(1), None).unwrap();
        let token = issue(&old_keys, 3, 1000, &[card(8)]).unwrap();
        let rotated = Keyring::new(key(2), Some(key(1))).unwrap();
        assert!(verify(&rotated, &token, 3, 1000).is_some());
        assert!(verify(&Keyring::new(key(2), None).unwrap(), &token, 3, 1000).is_none());
        let mut paid_placement = card(8);
        paid_placement.editorial = Some(EditorialPlacement {
            campaign_id: 1,
            revision: 1,
            slot: PromotionSlot::HomeFeatured,
        });
        assert!(issue(&rotated, 3, 1000, &[paid_placement]).is_none());
    }

    fn submission(token: &[u8], tag_from: &[u8]) -> Vec<u8> {
        let mut bytes = u16::try_from(token.len()).unwrap().to_be_bytes().to_vec();
        bytes.extend_from_slice(token);
        let mut frame = [0; 39];
        frame[..4].copy_from_slice(&[1, 1, 1, 0]);
        frame[4..36].copy_from_slice(&tag_from[tag_from.len() - TAG_BYTES..]);
        frame[36] = 1;
        bytes.extend_from_slice(&frame);
        bytes
    }

    #[test]
    fn frame_binding_and_freshness_are_independent() {
        let keys = Keyring::new(key(1), None).unwrap();
        let token = issue(&keys, 3, 1000, &[card(8)]).unwrap();
        let other = issue(&keys, 3, 1000, &[card(9)]).unwrap();
        let good = submission(&token, &token);
        let authenticated = authenticate_submission(&keys, &good, 3).unwrap();
        assert_eq!(authenticated.marker().cards, vec![card(8)]);
        assert_eq!(authenticated.frame().masks, [1, 0, 0]);
        assert_eq!(authenticated.frame_bytes().len(), 39);
        assert!(authenticated.permits_new_admission_at(1000));
        assert!(!authenticated.permits_new_admission_at(1000 + TTL_MS));
        assert!(authenticate_submission(&keys, &submission(&other, &token), 3).is_none());
        assert!(authenticate_submission(&keys, &good, 4).is_none());
        assert!(authenticate_submission(&keys, &good[..good.len() - 1], 3).is_none());
        let mut oversized = good;
        oversized.resize(MAX_SUBMISSION_BYTES + 1, 0);
        assert!(authenticate_submission(&keys, &oversized, 3).is_none());
    }
}
