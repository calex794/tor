//! Candidate signed admission for an externally authorized reading scope.
//! This is not a login token, chapter access grant, or proof of human attention.
use super::{ReadingFrame, SESSION_SLOTS, SLOT_SECONDS, WINDOW_SLOTS};
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};

mod offer;

type HmacSha256 = Hmac<Sha256>;
pub type Tag = [u8; 32];
pub const GRANT_SECONDS: u64 = 900;
const DOMAIN: &[u8] = b"tor.flow.reading-grant.v1\0";

/// Only the verified reader control path constructs these commands. A frame cannot
/// mint its own scope or select a chapter.
pub enum GrantRequest {
    Start([u8; 56]),
    Renew(Tag),
    Forget(Tag),
}

pub struct GrantReply {
    pub server_time_ms: u64,
    pub tag: Tag,
    pub issued_at: u64,
    pub expires_at: u64,
}

/// Provenance is independently authorized for the exact edition, not
/// inferred from its current price. Guest scope is per-render, not a person.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
#[repr(i16)]
pub enum ReadingSource {
    Current = 0,
    Saved = 1,
    Purchased = 2,
    Layer = 3,
    Archive = 4,
    Guest = 5,
}

impl ReadingSource {
    pub fn from_code(code: i16) -> Option<Self> {
        Some(match code {
            0 => Self::Current,
            1 => Self::Saved,
            2 => Self::Purchased,
            3 => Self::Layer,
            4 => Self::Archive,
            5 => Self::Guest,
            _ => return None,
        })
    }

    pub fn code(self) -> i16 {
        self as i16
    }

    pub fn guest(self) -> bool {
        self == Self::Guest
    }

    // Preserve the deployed current-FREE HMAC. Other source types have a
    // disjoint derived binding while the parent link uses the raw login.
    pub(crate) fn binding(self, raw: Tag) -> Tag {
        if self == Self::Current {
            return raw;
        }
        let mut hash = Sha256::new();
        hash.update(b"tor.flow.reading-source.v1\0");
        hash.update(self.code().to_be_bytes());
        hash.update(raw);
        hash.finalize().into()
    }
}

/// Construct only from current server authorization, never from frame data.
/// The binding is an opaque server-issued value, not an IP or fingerprint.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Scope {
    pub session_id: u64,
    pub edition_id: u64,
    pub epoch: u64,
    pub binding: [u8; 32],
    pub session_started_at: u64,
}

impl Scope {
    fn hard_end(self) -> Option<u64> {
        if self.session_id == 0
            || self.edition_id == 0
            || self.epoch == 0
            || self.binding == [0; 32]
        {
            return None;
        }
        self.session_started_at
            .checked_add(SESSION_SLOTS * SLOT_SECONDS)
    }
}

/// Keep grant metadata in the trusted issuer. The browser receives the tag;
/// a caller must resolve it to this metadata and independently check the live
/// scope, including revocation/closure, before admission.
#[derive(Clone, Copy)]
pub struct Grant {
    scope: Scope,
    key_id: u32,
    issued_at: u64,
    expires_at: u64,
}

/// Metadata from a trusted durable issuer, never from a browser frame.
/// Restoring this record is not authorization: admit still verifies the
/// HMAC, current server scope, epoch and database clock.
#[derive(Clone, Copy)]
pub struct GrantRecord {
    pub scope: Scope,
    pub key_id: u32,
    pub issued_at: u64,
    pub expires_at: u64,
}

impl Grant {
    pub fn record(self) -> GrantRecord {
        GrantRecord {
            scope: self.scope,
            key_id: self.key_id,
            issued_at: self.issued_at,
            expires_at: self.expires_at,
        }
    }

    pub fn restore(record: GrantRecord) -> Option<Self> {
        if record.key_id == 0 || expiry(record.scope, record.issued_at)? != record.expires_at {
            return None;
        }
        Some(Self {
            scope: record.scope,
            key_id: record.key_id,
            issued_at: record.issued_at,
            expires_at: record.expires_at,
        })
    }

    pub fn expires_at(self) -> u64 {
        self.expires_at
    }
}

pub struct GrantKey {
    id: u32,
    bytes: [u8; 32],
}

impl GrantKey {
    pub fn new(id: u32, bytes: [u8; 32]) -> Option<Self> {
        (id != 0 && bytes != [0; 32]).then_some(Self { id, bytes })
    }
}

pub struct GrantKeyring {
    active: GrantKey,
    previous: Option<GrantKey>,
}

fn expiry(scope: Scope, issued_at: u64) -> Option<u64> {
    let end = scope.hard_end()?;
    if !(scope.session_started_at..end).contains(&issued_at) {
        return None;
    }
    Some(issued_at.checked_add(GRANT_SECONDS)?.min(end))
}

fn mac(key: &GrantKey, grant: Grant) -> Option<HmacSha256> {
    if key.id != grant.key_id || expiry(grant.scope, grant.issued_at)? != grant.expires_at {
        return None;
    }
    let mut mac = HmacSha256::new_from_slice(&key.bytes).ok()?;
    mac.update(DOMAIN);
    mac.update(&grant.key_id.to_be_bytes());
    mac.update(&grant.scope.session_id.to_be_bytes());
    mac.update(&grant.scope.edition_id.to_be_bytes());
    mac.update(&grant.scope.epoch.to_be_bytes());
    mac.update(&grant.scope.binding);
    mac.update(&grant.scope.session_started_at.to_be_bytes());
    mac.update(&grant.issued_at.to_be_bytes());
    mac.update(&grant.expires_at.to_be_bytes());
    Some(mac)
}

impl GrantKeyring {
    pub fn new(active: GrantKey, previous: Option<GrantKey>) -> Option<Self> {
        if previous.as_ref().is_some_and(|key| key.id == active.id) {
            return None;
        }
        Some(Self { active, previous })
    }

    /// The issuer supplies database time and an independently allowed scope.
    pub fn issue(&self, scope: Scope, now: u64) -> Option<(Tag, Grant)> {
        let grant = Grant {
            scope,
            key_id: self.active.id,
            issued_at: now,
            expires_at: expiry(scope, now)?,
        };
        let tag = mac(&self.active, grant)?.finalize().into_bytes().into();
        Some((tag, grant))
    }

    /// Recreate an already authorized response after a lost HTTP ACK.
    pub(crate) fn reproduce(&self, grant: Grant) -> Option<Tag> {
        let key = self.key(grant.key_id)?;
        Some(mac(key, grant)?.finalize().into_bytes().into())
    }

    fn key(&self, id: u32) -> Option<&GrantKey> {
        if id == self.active.id {
            Some(&self.active)
        } else {
            self.previous.as_ref().filter(|key| key.id == id)
        }
    }

    /// Verifies only the immutable record, including the independent binding.
    /// An expired grant permits lookup of an exact prior receipt only.
    pub(crate) fn authenticate(&self, grant: Grant, tag: &[u8]) -> Option<()> {
        let key = self.key(grant.key_id)?;
        mac(key, grant)?.verify_slice(tag).ok()?;
        Some(())
    }

    /// Reject new writes at expiry, including late delivery. A previously
    /// committed receipt may be resolved separately by the existing collector.
    /// The clock and live scope must be read within the admission transaction.
    pub fn admit(
        &self,
        grant: Grant,
        tag: &[u8],
        live_scope: Scope,
        now: u64,
        bytes: &[u8],
    ) -> Option<ReadingFrame> {
        if tag.len() != 32
            || grant.scope != live_scope
            || !(grant.issued_at..grant.expires_at).contains(&now)
        {
            return None;
        }
        self.authenticate(grant, tag)?;
        let frame = ReadingFrame::decode(bytes)?;
        let (window, foreground, _, _) = frame.parts();
        // Progress-only frames also need a window intersecting the grant.
        if window > now / SLOT_SECONDS
            || window.checked_add(WINDOW_SLOTS - 1)? < grant.issued_at / SLOT_SECONDS
        {
            return None;
        }
        if foreground != 0 {
            let first = window.checked_add(u64::from(foreground.trailing_zeros()))?;
            let last = window.checked_add(u64::from(31 - foreground.leading_zeros()))?;
            // Only full completed intervals after this grant was issued.
            if first < grant.issued_at.div_ceil(SLOT_SECONDS) || last >= now / SLOT_SECONDS {
                return None;
            }
        }
        Some(frame)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scope() -> Scope {
        Scope {
            session_id: 11,
            edition_id: 22,
            epoch: 3,
            binding: [7; 32],
            session_started_at: 89_970,
        }
    }

    fn ring() -> GrantKeyring {
        GrantKeyring::new(GrantKey::new(1, [1; 32]).unwrap(), None).unwrap()
    }

    #[test]
    fn rejects_wrong_scope_tampering_and_bad_wire() {
        let ring = ring();
        let scope = scope();
        let (tag, grant) = ring.issue(scope, 90_005).unwrap();
        let frame = ReadingFrame::new(3000, 6, 2, 1).unwrap();
        let bytes = frame.encode();
        assert_eq!(ring.admit(grant, &tag, scope, 90_100, &bytes), Some(frame));
        for wrong in [
            Scope {
                session_id: 12,
                ..scope
            },
            Scope {
                edition_id: 23,
                ..scope
            },
            Scope { epoch: 4, ..scope },
            Scope {
                binding: [8; 32],
                ..scope
            },
            Scope {
                session_started_at: 89_971,
                ..scope
            },
        ] {
            assert!(ring.admit(grant, &tag, wrong, 90_100, &bytes).is_none());
        }
        let mut bad = tag;
        bad[0] ^= 1;
        assert!(ring.admit(grant, &bad, scope, 90_100, &bytes).is_none());
        let forged = Grant {
            issued_at: grant.issued_at + 1,
            expires_at: grant.expires_at + 1,
            ..grant
        };
        assert!(ring.admit(forged, &tag, scope, 90_100, &bytes).is_none());
        assert!(ring
            .admit(grant, &tag, scope, 90_100, &bytes[..18])
            .is_none());
    }

    #[test]
    fn enforces_full_slots_and_progress_window() {
        let ring = ring();
        let scope = scope();
        let (tag, grant) = ring.issue(scope, 90_005).unwrap();
        for frame in [
            ReadingFrame::new(3000, 1, 0, 0).unwrap(),
            ReadingFrame::new(3000, 8, 0, 0).unwrap(),
            ReadingFrame::new(2970, 0, 0, 1).unwrap(),
            ReadingFrame::new(3030, 0, 0, 1).unwrap(),
        ] {
            assert!(ring
                .admit(grant, &tag, scope, 90_100, &frame.encode())
                .is_none());
        }
        let progress = ReadingFrame::new(3000, 0, 0, 1).unwrap();
        assert_eq!(
            ring.admit(grant, &tag, scope, 90_005, &progress.encode()),
            Some(progress)
        );
        assert!(ring
            .admit(grant, &tag, scope, 90_004, &progress.encode())
            .is_none());
        assert!(ring
            .admit(grant, &tag, scope, grant.expires_at(), &progress.encode())
            .is_none());
    }

    #[test]
    fn durable_record_restore_still_requires_authentication() {
        let old = ring();
        let scope = scope();
        let (tag, grant) = old.issue(scope, 90_005).unwrap();
        let record = grant.record();
        let rotated = GrantKeyring::new(
            GrantKey::new(2, [2; 32]).unwrap(),
            Some(GrantKey::new(1, [1; 32]).unwrap()),
        )
        .unwrap();
        let bytes = ReadingFrame::new(3000, 6, 2, 1).unwrap().encode();
        let restored = Grant::restore(record).unwrap();
        assert!(rotated
            .admit(restored, &tag, scope, 90_100, &bytes)
            .is_some());
        assert!(Grant::restore(GrantRecord {
            key_id: 0,
            ..record
        })
        .is_none());
        assert!(Grant::restore(GrantRecord {
            expires_at: record.expires_at + 1,
            ..record
        })
        .is_none());
        let tampered_scope = Scope {
            edition_id: 23,
            ..scope
        };
        let tampered = Grant::restore(GrantRecord {
            scope: tampered_scope,
            ..record
        })
        .unwrap();
        assert!(rotated
            .admit(tampered, &tag, tampered_scope, 90_100, &bytes)
            .is_none());
        assert!(rotated
            .admit(restored, &tag, scope, record.expires_at, &bytes)
            .is_none());
    }

    #[test]
    fn rotation_renewal_and_hard_cap() {
        let old = ring();
        let scope = scope();
        let (tag, grant) = old.issue(scope, 90_005).unwrap();
        let rotated = GrantKeyring::new(
            GrantKey::new(2, [2; 32]).unwrap(),
            Some(GrantKey::new(1, [1; 32]).unwrap()),
        )
        .unwrap();
        let bytes = ReadingFrame::new(3000, 6, 2, 1).unwrap().encode();
        assert!(rotated.admit(grant, &tag, scope, 90_100, &bytes).is_some());
        let (new_tag, renewed) = rotated.issue(scope, 90_100).unwrap();
        assert!(rotated
            .admit(renewed, &new_tag, scope, 90_100, &bytes)
            .is_none());
        assert!(old
            .admit(renewed, &new_tag, scope, 90_100, &bytes)
            .is_none());
        let end = scope.hard_end().unwrap();
        let (_, final_grant) = rotated.issue(scope, end - 15).unwrap();
        assert_eq!(final_grant.expires_at(), end);
        assert!(rotated.issue(scope, end).is_none());
        let invalid = Scope {
            session_started_at: u64::MAX,
            ..scope
        };
        assert!(rotated.issue(invalid, u64::MAX).is_none());
    }
}
