//! Account-only reach over accepted card views. No browser identity.
use super::{manifest::MAX_CARDS, projection, witness::Tag};
use crate::domain::{
    exposure::ExposureError,
    reach_sketch::{ReachSketch, DEFAULT_REACH_PRECISION},
};
use hmac::{Hmac, Mac};
use sha2::Sha256;
use std::collections::BTreeMap;
use tor_contracts::exposure::CardObservation;

type HmacSha256 = Hmac<Sha256>;
const BIND_DOMAIN: &[u8] = b"tor.flow.reach.account.page.v1\0";
const HASH_DOMAIN: &[u8] = b"tor.flow.reach.account.card-view.v1\0";
const FORMAT: &[u8] = b"tor.flow.reach.account.p8.v1\0";
const DAY_MS: i64 = 86_400_000;

/// A separately managed server key, never the browser witness key.
/// The caller supplies only an already validated live canonical account.
pub struct AccountReachKey {
    version: u32,
    secret: [u8; 32],
    domain: u64,
}

/// Private page-specific binding. No raw account or stable public identifier.
pub struct PageBinding {
    version: u32,
    tag: Tag,
}

/// Candidate admission result. Never derived from the browser frame.
/// A durable adapter must retain the disposition of each accepted receipt.
#[derive(Clone, Copy)]
pub struct EligibleAccount {
    page: Tag,
    domain: u64,
    hash: u64,
}

impl AccountReachKey {
    pub fn new(version: u32, secret: [u8; 32]) -> Option<Self> {
        if version == 0 || secret == [0; 32] {
            return None;
        }
        // Key material as well as its generation scopes unions. An accidental
        // change under the same version must not silently double count.
        let mut mac = HmacSha256::new_from_slice(&secret).ok()?;
        mac.update(FORMAT);
        mac.update(&version.to_be_bytes());
        let bytes = mac.finalize().into_bytes();
        let domain = u64::from_be_bytes(bytes[..8].try_into().ok()?) >> 1;
        (domain != 0).then_some(Self {
            version,
            secret,
            domain,
        })
    }

    fn mac(&self, domain: &[u8], actor: Option<i64>) -> Option<HmacSha256> {
        let actor = actor.filter(|id| *id > 0)?;
        let mut mac = HmacSha256::new_from_slice(&self.secret).ok()?;
        mac.update(domain);
        mac.update(&self.version.to_be_bytes());
        mac.update(&actor.to_be_bytes());
        Some(mac)
    }

    pub fn bind(&self, page: Tag, actor: Option<i64>) -> Option<PageBinding> {
        let mut mac = self.mac(BIND_DOMAIN, actor)?;
        mac.update(&page);
        Some(PageBinding {
            version: self.version,
            tag: mac.finalize().into_bytes().into(),
        })
    }

    /// Missing, changed, revoked or mismatched actors contribute no reach.
    pub fn admit(
        &self,
        page: Tag,
        binding: &PageBinding,
        actor: Option<i64>,
    ) -> Option<EligibleAccount> {
        if binding.version != self.version {
            return None;
        }
        let mut mac = self.mac(BIND_DOMAIN, actor)?;
        mac.update(&page);
        mac.verify_slice(&binding.tag).ok()?;
        let hash = self.mac(HASH_DOMAIN, actor)?.finalize().into_bytes();
        Some(EligibleAccount {
            page,
            domain: self.domain,
            hash: u64::from_be_bytes(hash[..8].try_into().ok()?),
        })
    }
}

impl PageBinding {
    pub(crate) fn tag(&self) -> &[u8] {
        &self.tag
    }
}

impl AccountReachKey {
    pub(crate) fn contribution(
        &self,
        page: Tag,
        tag: &[u8],
        actor: Option<i64>,
    ) -> Option<Vec<u8>> {
        let binding = PageBinding {
            version: self.version,
            tag: tag.try_into().ok()?,
        };
        self.admit(page, &binding, actor)?
            .singleton()
            .ok()
            .map(|one| one.encode())
    }
}

impl EligibleAccount {
    fn singleton(self) -> Result<ReachSketch, ExposureError> {
        let mut result = ReachSketch::new(DEFAULT_REACH_PRECISION, self.domain)
            .map_err(|_| ExposureError::Unavailable)?;
        result.insert_hash(self.hash);
        Ok(result)
    }
}

/// Site means the union of qualifying card views, not site visits.
/// Book scope combines occurrences across surfaces; campaign reach is separate.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum ReachScope {
    Site,
    Book(i64),
}

pub struct ReachDelta {
    pub covered_views: i64,
    pub sketch: ReachSketch,
}

pub struct AccountReachProjection {
    pub exact: projection::Projection,
    pub day_ms: i64,
    pub scopes: BTreeMap<ReachScope, ReachDelta>,
}

fn add(
    scopes: &mut BTreeMap<ReachScope, ReachDelta>,
    scope: ReachScope,
    account: &ReachSketch,
) -> Result<(), ExposureError> {
    use std::collections::btree_map::Entry;
    let delta = match scopes.entry(scope) {
        Entry::Occupied(entry) => entry.into_mut(),
        Entry::Vacant(entry) => entry.insert(ReachDelta {
            covered_views: 0,
            sketch: account.clone(),
        }),
    };
    if delta.sketch != *account {
        return Err(ExposureError::Unavailable);
    }
    delta.covered_views += 1;
    Ok(())
}

/// Use the same durable ordinal and first-view semantics as exact FLOW.
/// Unknown first views cannot be retroactively attributed by a later replay.
/// The adapter must supply persisted admission dispositions, not a live actor
/// at worker execution time. All output is bounded by the existing page limit.
pub fn project_account_reach(
    page: Tag,
    issued_ms: i64,
    cards: &[CardObservation],
    prior: projection::Masks,
    register: bool,
    receipts: &[(projection::Masks, Option<EligibleAccount>)],
) -> Result<AccountReachProjection, ExposureError> {
    if receipts.len() > 8 {
        return Err(ExposureError::Invalid);
    }
    let mut admitted = Vec::with_capacity(receipts.len());
    for (masks, account) in receipts {
        let sketch = account
            .filter(|a| a.page == page)
            .map(EligibleAccount::singleton)
            .transpose()?;
        admitted.push((*masks, sketch));
    }
    project_admitted(issued_ms, cards, prior, register, &admitted)
}

/// Only the single p8 register is carried across a restart. No account,
/// stable hash, session or key is needed when projecting accepted receipts.
pub(crate) fn project_admitted(
    issued_ms: i64,
    cards: &[CardObservation],
    prior: projection::Masks,
    register: bool,
    receipts: &[(projection::Masks, Option<ReachSketch>)],
) -> Result<AccountReachProjection, ExposureError> {
    if issued_ms < 0
        || !(1..=MAX_CARDS).contains(&cards.len())
        || cards.iter().any(|card| !card.valid())
        || receipts.len() > 8
    {
        return Err(ExposureError::Invalid);
    }
    let masks: Vec<_> = receipts.iter().map(|(masks, _)| *masks).collect();
    let exact = projection::project(cards.len(), prior, register, &masks)?;
    let mut scopes = BTreeMap::new();
    let mut seen = prior[1];
    for (masks, account) in receipts {
        let fresh = masks[1] & !seen;
        seen |= masks[1];
        let Some(account) = account else {
            continue;
        };
        if fresh == 0 {
            continue;
        }
        if account.precision() != DEFAULT_REACH_PRECISION || account.encoded_len() != 15 {
            return Err(ExposureError::Unavailable);
        }
        for (index, card) in cards.iter().enumerate() {
            if fresh & (1_u128 << index) != 0 {
                add(&mut scopes, ReachScope::Site, account)?;
                add(&mut scopes, ReachScope::Book(card.book_id), account)?;
            }
        }
    }
    Ok(AccountReachProjection {
        exact,
        day_ms: issued_ms - issued_ms % DAY_MS,
        scopes,
    })
}

#[cfg(test)]
mod tests;
