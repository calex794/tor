//! Authenticate immutable page metadata, not human attention or book access.
use super::{
    manifest,
    reading_session::grant::{GrantKey, GrantKeyring},
};
use crate::domain::exposure::PROOF_TTL_SECONDS;
use hmac::{Hmac, Mac};
use rand::{rngs::OsRng, RngCore};
use sha2::{Digest, Sha256};
use tor_contracts::exposure::CardObservation;

pub type Tag = [u8; 32];
type HmacSha256 = Hmac<Sha256>;
const DOMAIN: &[u8] = b"tor.flow.page-witness.v1\0";
const TTL_MS: i64 = PROOF_TTL_SECONDS * 1000;

#[derive(Clone)]
pub struct Key {
    id: u32,
    bytes: [u8; 32],
}
impl Key {
    pub fn new(id: u32, bytes: [u8; 32]) -> Option<Self> {
        (id != 0 && bytes != [0; 32]).then_some(Self { id, bytes })
    }
}

/// Persist only this witness, not the bearer tag. All fields are authenticated.
#[derive(Clone)]
pub struct Witness {
    pub key_id: u32,
    pub nonce: Tag,
    pub issued_ms: i64,
    pub expires_ms: i64,
    pub manifest: Vec<u8>,
    pub digest: Tag,
}

pub struct Keyring {
    active: Key,
    previous: Option<Key>,
}

fn mac(key: &Key, row: &Witness) -> Option<HmacSha256> {
    if key.id != row.key_id
        || row.issued_ms < 0
        || row.issued_ms.checked_add(TTL_MS)? != row.expires_ms
        || row.manifest.len() > 3202
    {
        return None;
    }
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

impl Keyring {
    /// Reading-only installations have no shadow signing configuration.
    /// This process key lives exactly as long as its managed FLOW worker.
    /// Another worker cannot admit these grants across an epoch boundary.
    pub fn for_reading_epoch() -> Option<Self> {
        let mut bytes = [0; 32];
        OsRng.try_fill_bytes(&mut bytes).ok()?;
        Self::new(Key::new(1, bytes)?, None)
    }

    pub fn new(active: Key, previous: Option<Key>) -> Option<Self> {
        if previous.as_ref().is_some_and(|key| key.id == active.id) {
            return None;
        }
        Some(Self { active, previous })
    }

    /// Reuse FLOW rotation without exposing secret bytes to the HTTP adapter.
    /// The reading HMAC has a separate, fixed protocol domain.
    pub fn reading_grants(&self) -> Option<GrantKeyring> {
        let active = GrantKey::new(self.active.id, self.active.bytes)?;
        let previous = match self.previous.as_ref() {
            Some(key) => Some(GrantKey::new(key.id, key.bytes)?),
            None => None,
        };
        GrantKeyring::new(active, previous)
    }

    /// The repository supplies its transaction's database clock, then commits
    /// the witness before returning the bearer tag to the browser.
    pub fn issue(&self, issued_ms: i64, cards: &[CardObservation]) -> Option<(Tag, Witness)> {
        let manifest = manifest::pack(cards).ok()?;
        let mut nonce = [0; 32];
        OsRng.try_fill_bytes(&mut nonce).ok()?;
        let mut row = Witness {
            key_id: self.active.id,
            nonce,
            issued_ms,
            expires_ms: issued_ms.checked_add(TTL_MS)?,
            manifest,
            digest: [0; 32],
        };
        let tag: Tag = mac(&self.active, &row)?.finalize().into_bytes().into();
        row.digest = Sha256::digest(tag).into();
        Some((tag, row))
    }

    /// Authenticate a stored witness before looking up an existing receipt.
    /// This does NOT authorize new admission after expiry; call verify for that.
    pub fn authenticate(&self, tag: &[u8], row: &Witness) -> Option<Vec<CardObservation>> {
        if tag.len() != 32 {
            return None;
        }
        let digest: Tag = Sha256::digest(tag).into();
        if row.digest != digest {
            return None;
        }
        let key = if row.key_id == self.active.id {
            &self.active
        } else {
            self.previous.as_ref().filter(|key| key.id == row.key_id)?
        };
        mac(key, row)?.verify_slice(tag).ok()?;
        manifest::unpack(&row.manifest).ok()
    }

    pub fn verify(&self, tag: &[u8], row: &Witness, now_ms: i64) -> Option<Vec<CardObservation>> {
        if !(row.issued_ms..row.expires_ms).contains(&now_ms) {
            return None;
        }
        self.authenticate(tag, row)
    }
}
