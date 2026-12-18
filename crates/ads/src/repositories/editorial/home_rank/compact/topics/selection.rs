use super::super::{Union, EDITORIAL_LIMIT, MAX_CANDIDATES, WALK_STRIDE};
use super::{Blocks, TieredIndex, TopicIndex};
use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};

// Merge a union of disjoint-tier, possibly overlapping topic lists in one
// cyclic key order. Filter before taking K distinct keys, never after LIMIT.
// Each cursor visits at most its own list once, including the wrap.
fn prefix<K: Copy + Ord>(
    lists: &[&Blocks<K>],
    start: K,
    limit: usize,
    mut allowed: impl FnMut(K) -> bool,
) -> Vec<K> {
    if limit == 0 {
        return Vec::new();
    }
    let mut positions = vec![0; lists.len()];
    let mut remaining = vec![0; lists.len()];
    let mut heap = BinaryHeap::new();
    for (i, list) in lists.iter().enumerate() {
        let n = list.len;
        if n == 0 {
            continue;
        }
        positions[i] = list.rank(start) % n;
        remaining[i] = n;
        let key = list.at(positions[i]);
        heap.push(Reverse((key < start, key, i)));
    }
    let mut output = Vec::with_capacity(limit);
    let mut last = None;
    while let Some(Reverse((_, key, i))) = heap.pop() {
        if last != Some(key) {
            last = Some(key);
            if allowed(key) {
                output.push(key);
                if output.len() == limit {
                    break;
                }
            }
        }
        remaining[i] -= 1;
        if remaining[i] != 0 {
            positions[i] = (positions[i] + 1) % lists[i].len;
            let next = lists[i].at(positions[i]);
            heap.push(Reverse((next < start, next, i)));
        }
    }
    output
}

// Use the exact global campaign order and hidden-adjusted rotation, not
// a rotation among matched campaigns (which would alter product semantics).
fn campaign_start(
    index: &TieredIndex,
    level: usize,
    bucket: u64,
    hidden: &[u64],
) -> Option<(u64, u64)> {
    let campaigns = Union::new(std::array::from_fn(|i| &index.tiers[i].campaigns), level);
    let mut excluded = Vec::new();
    for &id in hidden {
        if let Some(b) = index.book(id)
            && b.campaign != 0
            && b.eligible(level as u8)
        {
            excluded.push(campaigns.rank((b.campaign, id)));
        }
    }
    excluded.sort_unstable();
    excluded.dedup();
    let count = campaigns.len() - excluded.len();
    if count == 0 {
        return None;
    }
    let mut position = ((u128::from(bucket) * EDITORIAL_LIMIT as u128) % count as u128) as usize;
    for rank in excluded {
        if rank > position {
            break;
        }
        position += 1;
    }
    Some(campaigns.at(position))
}

// A sufficient witness set, not a truncated complete match set:
// first 128 matched campaigns; first 128 strong organic and first 256
// ordinary organic. The existing selector can use at most these reserves.
// The first K overall contains at least K-S entries after removing S
// selected strong IDs, even when some strong IDs lie outside that prefix.
pub(super) fn bounded_matches(
    index: &TieredIndex,
    topics: &TopicIndex,
    level: usize,
    bucket: u64,
    hidden: &[u64],
    all: [&[String]; 3],
    strong: [&[String]; 3],
) -> Vec<(u64, bool)> {
    let mut witness = BTreeMap::new();
    let allowed = |id| hidden.binary_search(&id).is_err();
    if let Some(start) = campaign_start(index, level, bucket, hidden) {
        for (_, id) in prefix(
            &topics.lists(all, level, |t| &t.editorial),
            start,
            EDITORIAL_LIMIT / 2,
            |(_, id)| allowed(id),
        ) {
            witness.insert(id, false);
        }
    }
    if let Some((lo, hi)) = index.public.extremes {
        let pivot =
            lo + ((u128::from(bucket) * u128::from(WALK_STRIDE)) % u128::from(hi - lo + 1)) as u64;
        for id in prefix(
            &topics.lists(all, level, |t| &t.organic),
            pivot,
            MAX_CANDIDATES / 2,
            allowed,
        ) {
            witness.insert(id, false);
        }
        for id in prefix(
            &topics.lists(strong, level, |t| &t.organic),
            pivot,
            MAX_CANDIDATES / 4,
            allowed,
        ) {
            witness.insert(id, true);
        }
    }
    assert!(witness.len() <= EDITORIAL_LIMIT / 2 + MAX_CANDIDATES * 3 / 4);
    witness.into_iter().collect()
}
