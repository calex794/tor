//! A short-lived, stateless proof of one server render. Opening a page
//! allocates no database state. Redemption requires the same live login.
use super::{GrantKey, GrantKeyring, HmacSha256, Mac, Tag};
use rand::{rngs::OsRng, RngCore};

const DOMAIN: &[u8] = b"tor.flow.reading-offer.v1\0";
const TTL: i64 = 120;

fn sign(key: &GrantKey, epoch: i64, binding: Tag, header: &[u8]) -> Option<HmacSha256> {
    if epoch <= 0 || binding == [0; 32] {
        return None;
    }
    let mut mac = HmacSha256::new_from_slice(&key.bytes).ok()?;
    mac.update(DOMAIN);
    mac.update(&key.id.to_be_bytes());
    mac.update(&epoch.to_be_bytes());
    mac.update(&binding);
    mac.update(header);
    Some(mac)
}

impl GrantKeyring {
    /// Short-lived lookup for one active login and FLOW epoch. No stable
    /// account identifier is needed to union concurrent page evidence.
    pub(crate) fn reading_link(&self, binding: Tag, epoch: i64) -> Option<Tag> {
        let mut mac = HmacSha256::new_from_slice(&self.active.bytes).ok()?;
        mac.update(b"tor.flow.reading-link.v1\0");
        mac.update(&epoch.to_be_bytes());
        mac.update(&binding);
        Some(mac.finalize().into_bytes().into())
    }

    pub fn reading_offer(
        &self,
        edition: i64,
        epoch: i64,
        binding: Tag,
        rendered: i64,
    ) -> Option<[u8; 56]> {
        if edition <= 0 || rendered < 0 {
            return None;
        }
        let mut bytes = [0; 56];
        OsRng.try_fill_bytes(&mut bytes[..8]).ok()?;
        bytes[0] &= 0x7f;
        bytes[8..16].copy_from_slice(&edition.to_be_bytes());
        bytes[16..24].copy_from_slice(&rendered.to_be_bytes());
        let mac = sign(&self.active, epoch, binding, &bytes[..24])?;
        bytes[24..].copy_from_slice(&mac.finalize().into_bytes());
        Some(bytes)
    }

    pub(crate) fn verify_offer(
        &self,
        bytes: &[u8; 56],
        epoch: i64,
        binding: Tag,
        now: i64,
    ) -> Option<(i64, i64, i64)> {
        let valid = std::iter::once(&self.active)
            .chain(&self.previous)
            .any(|key| {
                sign(key, epoch, binding, &bytes[..24])
                    .is_some_and(|mac| mac.verify_slice(&bytes[24..]).is_ok())
            });
        let sid = i64::from_be_bytes(bytes[..8].try_into().ok()?);
        let edition = i64::from_be_bytes(bytes[8..16].try_into().ok()?);
        let rendered = i64::from_be_bytes(bytes[16..24].try_into().ok()?);
        (valid && sid > 0 && edition > 0 && (0..TTL).contains(&now.checked_sub(rendered)?))
            .then_some((sid, edition, rendered))
    }
}

#[test]
fn offer_is_bound_to_login_epoch_and_render_time() {
    let keys = GrantKeyring::new(GrantKey::new(5, [3; 32]).unwrap(), None).unwrap();
    let mut offer = keys.reading_offer(42, 4, [1; 32], 100).unwrap();
    let rotated = GrantKeyring::new(GrantKey::new(6, [4; 32]).unwrap(), Some(keys.active)).unwrap();
    let check = |bytes, epoch, binding, now| rotated.verify_offer(&bytes, epoch, binding, now);
    assert_eq!(check(offer, 4, [1; 32], 219).unwrap().1, 42);
    assert!(check(offer, 3, [1; 32], 100).is_none());
    assert!(check(offer, 4, [2; 32], 100).is_none());
    assert!(check(offer, 4, [1; 32], 99).is_none());
    assert!(check(offer, 4, [1; 32], 220).is_none());
    offer[15] ^= 1;
    assert!(check(offer, 4, [1; 32], 100).is_none());
}
