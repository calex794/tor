//! FLOW-NEXT-09: authenticated server-side issuance witness, test only.
//! No production issuer, secrets, HTTP endpoint, or database changes.
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use tor_recommendations::domain::exposure::PROOF_TTL_SECONDS;

pub(crate) type Tag = [u8; 32];
type HmacSha256 = Hmac<Sha256>;
const DOMAIN: &[u8] = b"tor.flow.page-witness.v1\0";
const TTL_MS: i64 = PROOF_TTL_SECONDS * 1000;

#[derive(Clone, Copy)]
pub(crate) struct Key {
    pub(crate) id: u32,
    pub(crate) bytes: [u8; 32],
}

#[derive(Clone)]
pub(crate) struct Witness {
    pub(crate) key_id: u32,
    pub(crate) nonce: [u8; 32],
    pub(crate) issued_ms: i64,
    pub(crate) expires_ms: i64,
    pub(crate) manifest: Vec<u8>,
    pub(crate) digest: Tag,
}

fn id(input: &mut &[u8]) -> Option<i64> {
    let (head, rest) = input.split_at_checked(8)?;
    *input = rest;
    Some(i64::from_be_bytes(head.try_into().ok()?))
}

// Independent decoder for the trusted canonical FLOW-NEXT manifest.
// Book and campaign IDs are positive; revision is nonnegative.
fn manifest_count(mut input: &[u8]) -> Option<u8> {
    if input.len() > 3202 {
        return None;
    }
    let (header, rest) = input.split_at_checked(2)?;
    let count = header[1];
    if header[0] != 1 || !(1..=128).contains(&count) {
        return None;
    }
    input = rest;
    for _ in 0..count {
        if id(&mut input)? <= 0 {
            return None;
        }
        let (&code, rest) = input.split_first()?;
        input = rest;
        match code {
            0..=4 => {}
            5..=8 if id(&mut input)? > 0 && id(&mut input)? >= 0 => {}
            _ => return None,
        }
    }
    input.is_empty().then_some(count)
}

fn mac(key: Key, row: &Witness) -> Option<HmacSha256> {
    if key.id == 0
        || key.id != row.key_id
        || row.issued_ms < 0
        || row.issued_ms.checked_add(TTL_MS)? != row.expires_ms
    {
        return None;
    }
    manifest_count(&row.manifest)?;
    let len = u16::try_from(row.manifest.len()).ok()?;
    let mut mac = HmacSha256::new_from_slice(&key.bytes).ok()?;
    mac.update(DOMAIN);
    mac.update(&row.key_id.to_be_bytes());
    mac.update(&row.nonce);
    mac.update(&row.issued_ms.to_be_bytes());
    mac.update(&row.expires_ms.to_be_bytes());
    mac.update(&len.to_be_bytes());
    mac.update(&row.manifest);
    Some(mac)
}

// The nonce here is injected deterministic test data. A real issuer must use
// OsRng, trusted database time and durable registration before releasing a tag.
fn issue(key: Key, nonce: Tag, issued_ms: i64, manifest: Vec<u8>) -> Option<(Tag, Witness)> {
    let mut row = Witness {
        key_id: key.id,
        nonce,
        issued_ms,
        expires_ms: issued_ms.checked_add(TTL_MS)?,
        manifest,
        digest: [0; 32],
    };
    let tag: Tag = mac(key, &row)?.finalize().into_bytes().into();
    row.digest = Sha256::digest(tag).into();
    Some((tag, row))
}

// A valid tag is not permission to view a book or proof of human attention.
// Load the durable witness by digest, then authenticate immutable fields.
// Old keys may verify but never issue after rotation.
fn verify(keys: &[Key], tag: &[u8], row: &Witness, now_ms: i64) -> Option<u8> {
    if tag.len() != 32 || !(row.issued_ms..row.expires_ms).contains(&now_ms) {
        return None;
    }
    let digest: Tag = Sha256::digest(tag).into();
    if row.digest != digest {
        return None;
    }
    let mut matches = keys.iter().filter(|key| key.id == row.key_id);
    let key = *matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    mac(key, row)?.verify_slice(tag).ok()?;
    manifest_count(&row.manifest)
}

// Rotation separates issuance from verification. Previous keys are verify-only.
pub(crate) struct Keyring {
    pub(crate) active: Key,
    pub(crate) previous: Option<Key>,
}

impl Keyring {
    pub(crate) fn issue(&self, nonce: Tag, now: i64, manifest: Vec<u8>) -> Option<(Tag, Witness)> {
        if self.previous.is_some_and(|key| key.id == self.active.id) {
            return None;
        }
        issue(self.active, nonce, now, manifest)
    }

    pub(crate) fn verify(&self, tag: &[u8], row: &Witness, now: i64) -> Option<u8> {
        match self.previous {
            Some(previous) => verify(&[self.active, previous], tag, row, now),
            None => verify(&[self.active], tag, row, now),
        }
    }
}

pub(crate) fn organic(ids: &[i64]) -> Vec<u8> {
    let mut bytes = vec![1, u8::try_from(ids.len()).unwrap()];
    for id in ids {
        bytes.extend_from_slice(&id.to_be_bytes());
        bytes.push(0);
    }
    bytes
}

const ISSUED: i64 = 1_700_000_000_000;

fn old_key() -> Key {
    Key {
        id: 7,
        bytes: std::array::from_fn(|i| u8::try_from(i + 1).unwrap()),
    }
}

fn nonce() -> Tag {
    std::array::from_fn(|i| u8::try_from(i + 33).unwrap())
}

#[test]
fn independent_hmac_vector_and_exact_ttl() {
    // Python standard-library hmac/struct reference, public fixture key only.
    let expected = [
        0x7b, 0x16, 0x41, 0x32, 0x6e, 0xa9, 0x4f, 0xfb, 0xb7, 0x66, 0x13, 0x8c, 0xa5, 0x1d, 0x69,
        0xf4, 0x82, 0x4b, 0x54, 0x27, 0x66, 0x91, 0x95, 0x58, 0x4d, 0x41, 0x81, 0xd2, 0x02, 0xc8,
        0xcd, 0x32,
    ];
    let key = old_key();
    let (tag, row) = issue(key, nonce(), ISSUED, organic(&[42, 42])).unwrap();
    assert_eq!(tag, expected);
    use tor_recommendations::domain::flow_engine::witness as engine;
    let ring = engine::Keyring::new(engine::Key::new(key.id, key.bytes).unwrap(), None).unwrap();
    let stored = engine::Witness {
        key_id: row.key_id,
        nonce: row.nonce,
        issued_ms: row.issued_ms,
        expires_ms: row.expires_ms,
        manifest: row.manifest.clone(),
        digest: row.digest,
    };
    let cards = ring.verify(&expected, &stored, ISSUED).unwrap();
    assert_eq!(cards.len(), 2);
    assert!(cards.iter().all(|card| card.book_id == 42));
    assert!(ring.verify(&expected, &stored, ISSUED + TTL_MS).is_none());
    assert!(ring.verify(&expected, &stored, ISSUED - 1).is_none());
    assert!(ring.authenticate(&expected, &stored).is_some());
    let (a, first) = ring.issue(ISSUED, &cards).unwrap();
    let (b, second) = ring.issue(ISSUED, &cards).unwrap();
    assert_ne!(a, b);
    assert_ne!(first.digest, second.digest);
    assert_eq!(ring.verify(&a, &first, ISSUED), Some(cards.clone()));
    assert!(ring.verify(&a, &second, ISSUED).is_none());
    let rotated = engine::Keyring::new(
        engine::Key::new(8, [91; 32]).unwrap(),
        Some(engine::Key::new(key.id, key.bytes).unwrap()),
    )
    .unwrap();
    assert_eq!(rotated.verify(&a, &first, ISSUED), Some(cards));
    assert!(engine::Key::new(0, key.bytes).is_none());
    assert!(engine::Key::new(7, [0; 32]).is_none());
    assert_eq!(verify(&[key], &tag, &row, ISSUED), Some(2));
    assert_eq!(verify(&[key], &tag, &row, ISSUED + TTL_MS - 1), Some(2));
    assert_eq!(verify(&[key], &tag, &row, ISSUED + TTL_MS), None);
    assert_eq!(verify(&[key], &tag, &row, ISSUED - 1), None);
    assert!(issue(key, nonce(), i64::MAX, organic(&[42])).is_none());
    assert!(issue(key, nonce(), -1, organic(&[42])).is_none());
}

#[test]
fn rotation_requires_known_unique_key_and_never_extends_old_ttl() {
    let old = old_key();
    let active = Key {
        id: 8,
        bytes: [91; 32],
    };
    let (old_tag, old_row) = issue(old, nonce(), ISSUED, organic(&[1])).unwrap();
    let ring = Keyring {
        active,
        previous: Some(old),
    };
    let (tag, row) = ring.issue(nonce(), ISSUED + 100, organic(&[1])).unwrap();
    assert_eq!(row.key_id, active.id);
    let now = ISSUED + 200;
    assert_ne!(tag, old_tag);
    assert_eq!(ring.verify(&old_tag, &old_row, now), Some(1));
    assert_eq!(ring.verify(&tag, &row, now), Some(1));
    let ambiguous = Keyring {
        active,
        previous: Some(active),
    };
    assert!(ambiguous.issue(nonce(), now, organic(&[1])).is_none());
    assert_eq!(verify(&[active, old], &old_tag, &old_row, now), Some(1));
    assert_eq!(verify(&[active, old], &tag, &row, now), Some(1));
    assert_eq!(verify(&[active], &old_tag, &old_row, now), None);
    assert_eq!(verify(&[old, old], &old_tag, &old_row, now), None);
    assert_eq!(verify(&[], &tag, &row, now), None);
    assert_eq!(
        verify(&[active, old], &old_tag, &old_row, ISSUED + TTL_MS),
        None
    );
    let wrong = Key {
        id: old.id,
        bytes: active.bytes,
    };
    assert_eq!(verify(&[wrong], &old_tag, &old_row, now), None);
}

#[test]
fn tampering_and_substitution_fail_closed() {
    let key = old_key();
    let (tag, row) = issue(key, nonce(), ISSUED, organic(&[1, 2])).unwrap();
    let now = ISSUED + 100;
    for i in 0..tag.len() {
        for bit in 0..8 {
            let mut altered = tag;
            altered[i] ^= 1 << bit;
            assert_eq!(verify(&[key], &altered, &row, now), None);
            // Even a corrupted lookup digest cannot authenticate a forged tag.
            let mut corrupt = row.clone();
            corrupt.digest = Sha256::digest(altered).into();
            assert_eq!(verify(&[key], &altered, &corrupt, now), None);
        }
    }
    for i in 0..row.manifest.len() {
        let mut corrupt = row.clone();
        corrupt.manifest[i] ^= 1;
        assert_eq!(verify(&[key], &tag, &corrupt, now), None);
    }
    for i in 0..row.nonce.len() {
        let mut corrupt = row.clone();
        corrupt.nonce[i] ^= 1;
        assert_eq!(verify(&[key], &tag, &corrupt, now), None);
    }
    let mut reordered = row.clone();
    reordered.manifest = organic(&[2, 1]);
    assert_eq!(verify(&[key], &tag, &reordered, now), None);
    let mut shifted = row.clone();
    shifted.issued_ms += 1;
    shifted.expires_ms += 1;
    assert_eq!(verify(&[key], &tag, &shifted, now), None);
    let mut extended = row.clone();
    extended.expires_ms += 1;
    assert_eq!(verify(&[key], &tag, &extended, now), None);
    let (other, other_row) = issue(key, [2; 32], ISSUED, row.manifest.clone()).unwrap();
    assert_ne!(other, tag);
    assert_eq!(verify(&[key], &other, &row, now), None);
    assert_eq!(verify(&[key], &tag, &other_row, now), None);
    assert_eq!(verify(&[key], &tag[..31], &row, now), None);
}

#[test]
fn manifest_bounds_editorial_metadata_and_all_occurrence_widths() {
    let key = old_key();
    for count in 1..=128 {
        let ids = vec![1; count];
        let (tag, row) = issue(key, nonce(), ISSUED, organic(&ids)).unwrap();
        assert_eq!(
            verify(&[key], &tag, &row, ISSUED),
            Some(u8::try_from(count).unwrap())
        );
        for end in 0..row.manifest.len() {
            assert!(manifest_count(&row.manifest[..end]).is_none());
        }
    }
    for bad in [
        organic(&[]),
        organic(&[0]),
        organic(&[-1]),
        organic(&[1; 129]),
    ] {
        assert!(issue(key, nonce(), ISSUED, bad).is_none());
    }
    let mut editorial = organic(&[42]);
    editorial[10] = 5;
    editorial.extend_from_slice(&1_i64.to_be_bytes());
    editorial.extend_from_slice(&0_i64.to_be_bytes());
    let (tag, row) = issue(key, nonce(), ISSUED, editorial.clone()).unwrap();
    assert_eq!(verify(&[key], &tag, &row, ISSUED), Some(1));
    for (offset, value) in [(10, 9), (18, 0), (19, 255)] {
        let mut bad = editorial.clone();
        bad[offset] = value;
        assert!(manifest_count(&bad).is_none());
    }
    let mut tampered = row;
    tampered.manifest[18] = 2;
    assert_eq!(verify(&[key], &tag, &tampered, ISSUED), None);
}
