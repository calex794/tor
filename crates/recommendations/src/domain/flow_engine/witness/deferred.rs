//! Experimental organic-only marker, independent of durable admission.
use super::{HmacSha256, Key, Keyring, TTL_MS, Tag, manifest};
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
    pub issued_ms: i64,
    pub expires_ms: i64,
    pub cards: Vec<CardObservation>,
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
        || !(issued_ms..expires_ms).contains(&now_ms)
    {
        return None;
    }
    let cards = manifest::unpack(&body[HEADER..]).ok()?;
    if cards.iter().any(|card| card.editorial.is_some()) {
        return None;
    }
    Some(VerifiedMarker {
        digest: Sha256::digest(tag).into(),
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
}
