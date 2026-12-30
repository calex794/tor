//! A-09. Process-local scheduling hints. Never returns an actor or authorizes a request.
use std::{
    collections::{hash_map::RandomState, BTreeSet, HashMap},
    hash::BuildHasher,
    net::IpAddr,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

mod context;
pub use context::{forget_account, verified};

type Digest = [u8; 32];
const TTL: Duration = Duration::from_secs(120);
const MAX_SESSIONS: usize = 4096;
const TOTAL: usize = 16;
const ORDINARY: usize = 12;
const SIGNED: usize = 14;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Work {
    Browse,
    Read,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Reputation {
    Unknown,
    Confirmed,
    Familiar,
    ChangedNetwork,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Refusal {
    Capacity,
    Account,
}

struct Hint {
    account: i64,
    network: Option<u64>,
    at: Instant,
}

#[derive(Default)]
struct State {
    sessions: HashMap<Digest, Hint>,
    expiry: BTreeSet<(Instant, Digest)>,
    network_keys: RandomState,
    active: usize,
    accounts: HashMap<i64, usize>,
}

impl State {
    fn network(&self, ip: Option<IpAddr>) -> Option<u64> {
        ip.map(|address| self.network_keys.hash_one(address.to_canonical()))
    }

    fn remove(&mut self, digest: &Digest) {
        if let Some(hint) = self.sessions.remove(digest) {
            self.expiry.remove(&(hint.at, *digest));
        }
    }

    fn remember(&mut self, digest: Digest, account: i64, ip: Option<IpAddr>, at: Instant) {
        self.remove(&digest);
        if self.sessions.len() >= MAX_SESSIONS
            && let Some((_, oldest)) = self.expiry.pop_first()
        {
            self.sessions.remove(&oldest);
        }
        let network = self.network(ip);
        self.sessions.insert(
            digest,
            Hint {
                account,
                network,
                at,
            },
        );
        self.expiry.insert((at, digest));
    }

    fn lookup(
        &mut self,
        digest: Option<&Digest>,
        ip: Option<IpAddr>,
        now: Instant,
    ) -> (Reputation, Option<i64>) {
        // Keep cleanup cost independent of traffic before an idle period.
        for _ in 0..4 {
            let Some(&(at, key)) = self.expiry.first() else {
                break;
            };
            if now.saturating_duration_since(at) < TTL {
                break;
            }
            self.remove(&key);
        }
        let Some(hint) = digest.and_then(|key| self.sessions.get(key)) else {
            return (Reputation::Unknown, None);
        };
        if now.saturating_duration_since(hint.at) >= TTL {
            return (Reputation::Unknown, None);
        }
        let level = match (hint.network, self.network(ip)) {
            (Some(old), Some(new)) if old == new => Reputation::Familiar,
            (Some(_), Some(_)) => Reputation::ChangedNetwork,
            _ => Reputation::Confirmed,
        };
        (level, Some(hint.account))
    }

    fn charge(
        &mut self,
        work: Work,
        level: Reputation,
        account: Option<i64>,
    ) -> Result<(), Refusal> {
        // One account shares a concurrency budget across devices and networks.
        let cap = if self.active >= ORDINARY { 2 } else { 4 };
        if let Some(id) = account
            && self.accounts.get(&id).copied().unwrap_or(0) >= cap
        {
            return Err(Refusal::Account);
        }
        let limit = match (level, work) {
            (Reputation::Unknown, _) => ORDINARY,
            (Reputation::ChangedNetwork, Work::Browse) => ORDINARY,
            (_, Work::Browse) => SIGNED,
            (_, Work::Read) => TOTAL,
        };
        if self.active >= limit {
            return Err(Refusal::Capacity);
        }
        self.active += 1;
        if let Some(id) = account {
            *self.accounts.entry(id).or_default() += 1;
        }
        Ok(())
    }
}

#[derive(Clone, Default)]
pub struct Admission(Arc<Mutex<State>>);

impl Admission {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|error| error.into_inner())
    }

    /// Called only on an authoritative database result. A miss invalidates
    /// the hint. Unavailability must not refresh it or create a new entry.
    pub fn verified(&self, digest: Digest, user: Option<i64>, ip: Option<IpAddr>) {
        let mut state = self.state();
        if let Some(account) = user.filter(|id| *id > 0) {
            state.remember(digest, account, ip, Instant::now());
        } else {
            state.remove(&digest);
        }
    }

    pub fn forget_account(&self, account: i64) {
        let mut state = self.state();
        let State {
            sessions, expiry, ..
        } = &mut *state;
        sessions.retain(|key, hint| {
            if hint.account == account {
                expiry.remove(&(hint.at, *key));
                return false;
            }
            true
        });
    }

    pub fn enter(
        &self,
        work: Work,
        digest: Option<&Digest>,
        ip: Option<IpAddr>,
    ) -> (Reputation, Result<Permit, Refusal>) {
        let mut state = self.state();
        let (level, account) = state.lookup(digest, ip, Instant::now());
        let result = state.charge(work, level, account).map(|()| Permit {
            gate: self.clone(),
            account,
        });
        (level, result)
    }
}

/// RAII also releases capacity on client disconnect, cancellation and unwind.
#[must_use]
pub struct Permit {
    gate: Admission,
    account: Option<i64>,
}

impl Drop for Permit {
    fn drop(&mut self) {
        let mut state = self.gate.state();
        state.active -= 1;
        if let Some(id) = self.account
            && let Some(count) = state.accounts.get_mut(&id)
        {
            *count -= 1;
            if *count == 0 {
                state.accounts.remove(&id);
            }
        }
    }
}

#[cfg(test)]
mod tests;
