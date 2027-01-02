//! Bounded private order cache. A token is not an entitlement.
//! No titles, counts, paid text or session tokens are cached.
use std::{
    collections::{HashSet, VecDeque},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tor_accounts::services::security::generate_session_token;
use tor_books::services::{
    authoring::AuthorError,
    owned_book_list::{OwnedBookListSpec, MAX_OWNER_SNAPSHOT_IDS},
};

// Provisional pilot budget. R01 load evidence must confirm it before release.
const TTL: Duration = Duration::from_secs(900);
const MAX_ENTRIES: usize = 128;
const MAX_ACTOR_ENTRIES: usize = 8;
const MAX_TOTAL_IDS: usize = 131_072;
// Preferences are bounded independently of the shorter frozen-order lifetime.
const PREFERENCE_TTL: Duration = Duration::from_secs(86_400);

#[derive(Clone)]
pub(super) struct FrozenOrder {
    pub(super) token: String,
    pub(super) spec: OwnedBookListSpec,
    pub(super) ids: Arc<[i64]>,
    pub(super) bulk_ids: Arc<[i64]>,
}

impl FrozenOrder {
    fn stored_ids(&self) -> usize {
        self.ids.len()
            + if Arc::ptr_eq(&self.ids, &self.bulk_ids) {
                0
            } else {
                self.bulk_ids.len()
            }
    }
}

struct Entry {
    actor: i64,
    session_digest: [u8; 32],
    created: Instant,
    order: FrozenOrder,
}

#[derive(Clone)]
pub(super) struct RememberedList {
    pub(super) token: String,
    pub(super) spec: OwnedBookListSpec,
    pub(super) page: usize,
}

struct Preference {
    actor: i64,
    session_digest: [u8; 32],
    viewed: Instant,
    list: RememberedList,
}

#[derive(Clone, Default)]
pub(in crate::auth) struct OwnerSnapshots(
    Arc<Mutex<VecDeque<Entry>>>,
    Arc<Mutex<VecDeque<Preference>>>,
);

impl OwnerSnapshots {
    pub(super) fn remembered(
        &self,
        actor: i64,
        digest: &[u8; 32],
        now: Instant,
    ) -> Option<RememberedList> {
        let mut preferences = self.1.lock().ok()?;
        preferences.retain(|entry| now.saturating_duration_since(entry.viewed) < PREFERENCE_TTL);
        preferences
            .iter()
            .find(|entry| entry.actor == actor && &entry.session_digest == digest)
            .map(|entry| entry.list.clone())
    }

    pub(super) fn remember(
        &self,
        actor: i64,
        digest: [u8; 32],
        order: &FrozenOrder,
        page: usize,
        now: Instant,
    ) {
        let Ok(mut preferences) = self.1.lock() else {
            return;
        };
        preferences.retain(|entry| {
            now.saturating_duration_since(entry.viewed) < PREFERENCE_TTL
                && !(entry.actor == actor && entry.session_digest == digest)
        });
        while preferences.len() >= MAX_ENTRIES {
            preferences.pop_front();
        }
        preferences.push_back(Preference {
            actor,
            session_digest: digest,
            viewed: now,
            list: RememberedList {
                token: order.token.clone(),
                spec: order.spec.clone(),
                page,
            },
        });
    }

    pub(super) fn find(
        &self,
        actor: i64,
        digest: &[u8; 32],
        token: Option<&str>,
        spec: Option<&OwnedBookListSpec>,
        now: Instant,
    ) -> Result<Option<FrozenOrder>, AuthorError> {
        let mut entries = self.0.lock().map_err(|_| AuthorError::Unavailable)?;
        entries.retain(|entry| now.saturating_duration_since(entry.created) < TTL);
        Ok(entries
            .iter()
            .rev()
            .find(|entry| {
                entry.actor == actor
                    && &entry.session_digest == digest
                    && match (token, spec) {
                        (Some(token), None) => entry.order.token == token,
                        (None, Some(spec)) => &entry.order.spec == spec,
                        _ => false,
                    }
            })
            .map(|entry| entry.order.clone()))
    }

    pub(super) fn insert(
        &self,
        actor: i64,
        digest: [u8; 32],
        spec: OwnedBookListSpec,
        candidates: (Vec<i64>, Vec<i64>),
        now: Instant,
        refresh: bool,
    ) -> Result<FrozenOrder, AuthorError> {
        let (ids, bulk_ids) = candidates;
        let bulk: HashSet<_> = bulk_ids.iter().copied().collect();
        if actor <= 0
            || bulk.len() != bulk_ids.len()
            || ids
                .iter()
                .copied()
                .filter(|id| bulk.contains(id))
                .ne(bulk_ids.iter().copied())
            || ids.len() > MAX_OWNER_SNAPSHOT_IDS
            || ids.iter().any(|id| *id <= 0)
            || ids.iter().copied().collect::<HashSet<_>>().len() != ids.len()
        {
            return Err(AuthorError::Invalid);
        }
        let mut entries = self.0.lock().map_err(|_| AuthorError::Unavailable)?;
        entries.retain(|entry| now.saturating_duration_since(entry.created) < TTL);
        // Concurrent first reads of an identical query share the same order.
        if !refresh
            && let Some(entry) = entries.iter().rev().find(|entry| {
                entry.actor == actor && entry.session_digest == digest && entry.order.spec == spec
            })
        {
            return Ok(entry.order.clone());
        }
        while entries.iter().filter(|entry| entry.actor == actor).count() >= MAX_ACTOR_ENTRIES {
            if let Some(index) = entries.iter().position(|entry| entry.actor == actor) {
                entries.remove(index);
            }
        }
        let new_storage = ids.len() + if ids == bulk_ids { 0 } else { bulk_ids.len() };
        while entries.len() >= MAX_ENTRIES
            || entries
                .iter()
                .map(|entry| entry.order.stored_ids())
                .sum::<usize>()
                + new_storage
                > MAX_TOTAL_IDS
        {
            entries.pop_front();
        }
        let same = ids == bulk_ids;
        let ids: Arc<[i64]> = ids.into();
        let bulk_ids = if same {
            Arc::clone(&ids)
        } else {
            bulk_ids.into()
        };
        let order = FrozenOrder {
            token: generate_session_token(),
            spec,
            ids,
            bulk_ids,
        };
        entries.push_back(Entry {
            actor,
            session_digest: digest,
            created: now,
            order: order.clone(),
        });
        Ok(order)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec() -> OwnedBookListSpec {
        OwnedBookListSpec::new(None, None, None, None, None).unwrap()
    }

    #[test]
    fn frozen_order_survives_refresh_but_is_not_shared_between_actors_or_sessions() {
        let store = OwnerSnapshots::default();
        let now = Instant::now();
        let first = store
            .insert(
                1,
                [1; 32],
                spec(),
                (vec![3, 1, 2], vec![3, 1, 2]),
                now,
                false,
            )
            .unwrap();
        let concurrent = store
            .insert(
                1,
                [1; 32],
                spec(),
                (vec![4, 2, 1, 3], vec![4, 2, 1, 3]),
                now,
                false,
            )
            .unwrap();
        assert_eq!(concurrent.token, first.token);
        let refreshed = store
            .insert(
                1,
                [1; 32],
                spec(),
                (vec![4, 2, 1, 3], vec![4, 2, 1, 3]),
                now,
                true,
            )
            .unwrap();
        assert_ne!(refreshed.token, first.token);
        let lookup = |actor, digest, at| {
            store
                .find(actor, &digest, Some(&first.token), None, at)
                .unwrap()
        };
        assert_eq!(&*lookup(1, [1; 32], now).unwrap().ids, &[3, 1, 2]);
        assert!(lookup(2, [1; 32], now).is_none());
        assert!(lookup(1, [2; 32], now).is_none());
        assert!(lookup(1, [1; 32], now + TTL).is_none());
    }

    #[test]
    fn bulk_subset_is_separate_and_frozen_role_filters_do_not_alias() {
        let store = OwnerSnapshots::default();
        let now = Instant::now();
        let mixed = store
            .insert(1, [1; 32], spec(), (vec![3, 2, 1], vec![3, 1]), now, false)
            .unwrap();
        assert_eq!(&*mixed.bulk_ids, &[3, 1]);
        assert_eq!(mixed.stored_ids(), 5);
        let role = spec().with_role_filter(Some("translator")).unwrap();
        let member = store
            .insert(1, [1; 32], role, (vec![2], vec![]), now, false)
            .unwrap();
        assert_ne!(member.token, mixed.token);
        assert!(member.bulk_ids.is_empty());
        for bulk in [vec![2, 3], vec![3, 3], vec![4]] {
            assert!(store
                .insert(1, [1; 32], spec(), (vec![3, 2, 1], bulk), now, true)
                .is_err());
        }
    }

    #[test]
    fn remembered_list_is_session_scoped_and_survives_order_expiration() {
        let store = OwnerSnapshots::default();
        let now = Instant::now();
        let spec = OwnedBookListSpec::new(Some("test"), None, None, None, Some(50)).unwrap();
        let order = store
            .insert(1, [1; 32], spec.clone(), (vec![1], vec![1]), now, false)
            .unwrap();
        store.remember(1, [1; 32], &order, 1, now);
        let saved = store.remembered(1, &[1; 32], now + TTL).unwrap();
        assert_eq!(saved.token, order.token);
        assert_eq!(saved.spec, spec);
        assert_eq!(saved.page, 1);
        assert!(store.remembered(2, &[1; 32], now).is_none());
        assert!(store.remembered(1, &[2; 32], now).is_none());
        assert!(store
            .find(1, &[1; 32], Some(&order.token), None, now + TTL)
            .unwrap()
            .is_none());
        assert!(store
            .remembered(1, &[1; 32], now + PREFERENCE_TTL)
            .is_none());
    }

    #[test]
    fn reject_invalid_orders_and_bound_actor_and_global_entries() {
        let store = OwnerSnapshots::default();
        let now = Instant::now();
        for ids in [vec![0], vec![1, 1], vec![1; MAX_OWNER_SNAPSHOT_IDS + 1]] {
            assert!(store
                .insert(1, [1; 32], spec(), (ids, Vec::new()), now, true)
                .is_err());
        }
        let first = store
            .insert(1, [1; 32], spec(), (vec![1], vec![1]), now, true)
            .unwrap();
        for _ in 0..MAX_ACTOR_ENTRIES {
            store
                .insert(1, [1; 32], spec(), (vec![1], vec![1]), now, true)
                .unwrap();
        }
        assert!(store
            .find(1, &[1; 32], Some(&first.token), None, now)
            .unwrap()
            .is_none());
        for actor in 2..=(MAX_ENTRIES as i64 + 2) {
            store
                .insert(
                    actor,
                    [1; 32],
                    spec(),
                    (vec![actor], vec![actor]),
                    now,
                    true,
                )
                .unwrap();
        }
        assert!(store.0.lock().unwrap().len() <= MAX_ENTRIES);
        let ids: Vec<_> = (1..=MAX_OWNER_SNAPSHOT_IDS as i64).collect();
        for actor in 1..=10 {
            store
                .insert(
                    actor,
                    [1; 32],
                    spec(),
                    (ids.clone(), ids.clone()),
                    now,
                    true,
                )
                .unwrap();
        }
        let entries = store.0.lock().unwrap();
        assert!(
            entries
                .iter()
                .map(|entry| entry.order.stored_ids())
                .sum::<usize>()
                <= MAX_TOTAL_IDS
        );
    }
}
