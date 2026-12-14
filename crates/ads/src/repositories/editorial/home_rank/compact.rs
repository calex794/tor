//! Exact disjoint access-tier indexes over stable book IDs.
use super::blocks::{entry_key, Blocks, Entry, Tier, Work};
use super::model::{Book, EDITORIAL_LIMIT, MAX_CANDIDATES, WALK_STRIDE};
use std::{cmp::Reverse, mem::size_of, sync::Arc};

struct Union<'a, T: Copy + Ord> {
    parts: [Option<&'a Blocks<T>>; 3],
}

impl<'a, T: Copy + Ord> Union<'a, T> {
    fn new(parts: [&'a Blocks<T>; 3], level: usize) -> Self {
        assert!(level < 3);
        Self {
            parts: std::array::from_fn(|i| (i <= level).then_some(parts[i])),
        }
    }

    fn len(&self) -> usize {
        self.parts.iter().flatten().map(|b| b.len).sum()
    }

    fn rank(&self, key: T) -> usize {
        self.parts.iter().flatten().map(|b| b.rank(key)).sum()
    }

    // All keys are disjoint. A candidate with combined strict lower rank r
    // is the exact r-th key. Search each constituent, not the full catalogue.
    fn at(&self, rank: usize) -> T {
        assert!(rank < self.len());
        for part in self.parts.iter().flatten() {
            let (mut lo, mut hi) = (0, part.len);
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                let key = part.at(mid);
                if self.rank(key) < rank {
                    lo = mid + 1;
                } else {
                    hi = mid;
                }
            }
            if lo < part.len {
                let key = part.at(lo);
                if self.rank(key) == rank {
                    return key;
                }
            }
        }
        panic!("union rank missing");
    }

    fn iter(&self, start: Option<T>) -> Cursor<'a, T> {
        let positions = std::array::from_fn(|i| {
            self.parts[i].map_or(0, |b| start.map_or(0, |key| b.rank(key)))
        });
        let heads = std::array::from_fn(|i| {
            self.parts[i].and_then(|b| (positions[i] < b.len).then(|| b.at(positions[i])))
        });
        Cursor {
            parts: self.parts,
            positions,
            heads,
        }
    }
}

struct Cursor<'a, T: Copy + Ord> {
    parts: [Option<&'a Blocks<T>>; 3],
    positions: [usize; 3],
    heads: [Option<T>; 3],
}

impl<T: Copy + Ord> Iterator for Cursor<'_, T> {
    type Item = T;

    fn next(&mut self) -> Option<T> {
        let i = (0..3)
            .filter(|&i| self.heads[i].is_some())
            .min_by_key(|&i| self.heads[i])?;
        let key = self.heads[i].unwrap();
        let part = self.parts[i].unwrap();
        self.positions[i] += 1;
        self.heads[i] = (self.positions[i] < part.len).then(|| part.at(self.positions[i]));
        Some(key)
    }
}

// Public walk bounds depend on raw public flags, including rows that are
// ineligible for all tiers. Cache extrema per immutable source leaf instead
// of retaining a second sorted ID for every public Book.
#[derive(Clone)]
struct PublicBounds {
    leaves: Vec<Option<(u64, u64)>>,
    extremes: Option<(u64, u64)>,
}

impl PublicBounds {
    fn scan(leaf: &[Entry]) -> Option<(u64, u64)> {
        let lo = leaf.iter().find(|e| e.0.public)?.0.id;
        let hi = leaf.iter().rfind(|e| e.0.public)?.0.id;
        Some((lo, hi))
    }

    fn from_leaves(leaves: Vec<Option<(u64, u64)>>) -> Self {
        let lo = leaves.iter().flatten().next().map(|p| p.0);
        let hi = leaves.iter().rev().flatten().next().map(|p| p.1);
        Self {
            leaves,
            extremes: lo.zip(hi),
        }
    }

    fn build(source: &Blocks<Entry>) -> Self {
        Self::from_leaves(source.leaves.iter().map(|leaf| Self::scan(leaf)).collect())
    }

    fn updated(&self, old: &Blocks<Entry>, next: &Blocks<Entry>, work: &mut Work) -> Self {
        let mut j = 0;
        let mut summaries = Vec::with_capacity(next.leaves.len());
        // Sorted source leaves; shared Arc identity is a proof that this
        // exact leaf is unchanged, even after directory insert/delete.
        for leaf in &next.leaves {
            let first = leaf[0].0.id;
            while j < old.leaves.len() && old.leaves[j][0].0.id < first {
                j += 1;
            }
            let summary = if j < old.leaves.len() && Arc::ptr_eq(leaf, &old.leaves[j]) {
                self.leaves[j]
            } else {
                work.touched += leaf.len();
                Self::scan(leaf)
            };
            summaries.push(summary);
        }
        Self::from_leaves(summaries)
    }

    fn bytes(&self) -> usize {
        self.leaves.capacity() * size_of::<Option<(u64, u64)>>()
    }

    #[cfg(test)]
    fn check(&self, source: &Blocks<Entry>) {
        let exact = Self::build(source);
        assert_eq!(self.leaves, exact.leaves);
        assert_eq!(self.extremes, exact.extremes);
    }
}

fn same_book(a: Book, b: Book) -> bool {
    (
        a.id,
        a.created,
        a.campaign,
        a.tier,
        a.audience,
        a.public,
        a.pending_deletion,
    ) == (
        b.id,
        b.created,
        b.campaign,
        b.tier,
        b.audience,
        b.public,
        b.pending_deletion,
    )
}

#[derive(Clone)]
pub(super) struct TieredIndex {
    source: Blocks<Entry>,
    public: PublicBounds,
    tiers: [Tier; 3],
}

fn min_tier(book: Book) -> Option<usize> {
    (book.tier <= 2 && book.eligible(book.tier)).then_some(usize::from(book.tier))
}

impl TieredIndex {
    pub(super) fn build(books: &[Book]) -> Self {
        assert!(books.iter().all(|b| b.id > 0));
        let tiers = std::array::from_fn(|level| {
            let mut recent = Vec::new();
            let mut walk = Vec::new();
            let mut campaigns = Vec::new();
            for &b in books.iter().filter(|b| min_tier(**b) == Some(level)) {
                if b.campaign == 0 {
                    recent.push(Reverse((b.created, b.id)));
                    walk.push(b.id);
                } else {
                    campaigns.push((b.campaign, b.id));
                }
            }
            Tier {
                recent: Blocks::build(recent),
                walk: Blocks::build(walk),
                campaigns: Blocks::build(campaigns),
            }
        });
        let source = Blocks::build(books.iter().copied().map(Entry).collect());
        let public = PublicBounds::build(&source);
        Self {
            source,
            public,
            tiers,
        }
    }

    pub(super) fn bytes(&self) -> usize {
        self.source.bytes()
            + self.public.bytes()
            + self.tiers.iter().map(Tier::bytes).sum::<usize>()
    }

    #[cfg(test)]
    pub(super) fn check(&self) {
        self.source.check();
        self.public.check(&self.source);
        for tier in &self.tiers {
            tier.check();
        }
        let mut counts = [0; 3];
        for i in 0..self.source.len {
            if let Some(level) = min_tier(self.source.at(i).0) {
                counts[level] += 1;
            }
        }
        for (i, tier) in self.tiers.iter().enumerate() {
            assert_eq!(tier.recent.len, tier.walk.len);
            assert_eq!(tier.campaigns.len + tier.walk.len, counts[i]);
        }
    }

    pub(super) fn len(&self) -> usize {
        self.source.len
    }

    pub(super) fn book(&self, id: u64) -> Option<Book> {
        self.source.get(entry_key(id)).map(|entry| entry.0)
    }

    pub(super) fn apply(&self, changes: &[(u64, Option<Book>)]) -> Self {
        self.updated(changes).0
    }

    fn updated(&self, changes: &[(u64, Option<Book>)]) -> (Self, Work) {
        assert!(changes.len() <= 1024);
        assert!(changes.windows(2).all(|p| p[0].0 < p[1].0));
        let mut work = Work::default();
        let mut next = self.clone();
        for &(id, new) in changes {
            assert!(id > 0);
            if let Some(b) = new {
                assert_eq!(b.id, id);
            }
            let old = next.source.get(entry_key(id)).map(|e| e.0);
            match (old, new) {
                (Some(a), Some(b)) if same_book(a, b) => continue,
                (Some(_), Some(b)) => next.source.replace_same_key(Entry(b), &mut work),
                (Some(a), None) => next.source.remove(Entry(a), &mut work),
                (None, Some(b)) => next.source.insert(Entry(b), &mut work),
                (None, None) => continue,
            }

            let from = old.and_then(min_tier);
            let to = new.and_then(min_tier);
            match (from, to) {
                (Some(a), Some(b)) if a == b => {
                    let before = old.unwrap();
                    let after = new.unwrap();
                    let tier = &mut next.tiers[a];
                    if before.campaign == 0 && after.campaign == 0 {
                        // A date edit does not touch the organic-ID walk.
                        if before.created != after.created {
                            tier.recent.remove(Reverse((before.created, id)), &mut work);
                            tier.recent.insert(Reverse((after.created, id)), &mut work);
                        }
                    } else if before.campaign != after.campaign {
                        tier.remove(before, &mut work);
                        tier.add(after, &mut work);
                    }
                }
                _ => {
                    if let Some(level) = from {
                        next.tiers[level].remove(old.unwrap(), &mut work);
                    }
                    if let Some(level) = to {
                        next.tiers[level].add(new.unwrap(), &mut work);
                    }
                }
            }
        }
        next.source.finish();
        next.public = self.public.updated(&self.source, &next.source, &mut work);
        for tier in &mut next.tiers {
            tier.finish();
        }
        (next, work)
    }

    #[cfg(test)]
    pub(super) fn select(
        &self,
        level: usize,
        bucket: u64,
        hidden: &[u64],
        valid: bool,
        all_hidden: bool,
    ) -> (Vec<u64>, Vec<u64>) {
        if !valid || all_hidden {
            return (Vec::new(), Vec::new());
        }
        self.select_preferred(level, bucket, hidden, &[])
    }

    /// The SQL caller supplies a COMPLETE bounded set of live topic matches.
    /// No match set is truncated. Strong matches are a subset of all matches.
    pub(super) fn select_preferred(
        &self,
        level: usize,
        bucket: u64,
        hidden: &[u64],
        matched: &[(u64, bool)],
    ) -> (Vec<u64>, Vec<u64>) {
        let campaigns = Union::new(std::array::from_fn(|i| &self.tiers[i].campaigns), level);
        let recent = Union::new(std::array::from_fn(|i| &self.tiers[i].recent), level);
        let walk = Union::new(std::array::from_fn(|i| &self.tiers[i].walk), level);
        let allowed = |id: u64| hidden.binary_search(&id).is_err();
        let mut excluded = Vec::new();
        for &id in hidden {
            if let Some(b) = self.book(id)
                && b.campaign != 0
                && b.eligible(level as u8)
            {
                excluded.push(campaigns.rank((b.campaign, id)));
            }
        }
        excluded.sort_unstable();
        excluded.dedup();
        let count = campaigns.len() - excluded.len();

        let mut matching_campaigns = Vec::new();
        let mut matching_organic = Vec::new();
        for &(id, strong) in matched {
            if !allowed(id) {
                continue;
            }
            if let Some(b) = self.book(id)
                && b.eligible(level as u8)
            {
                if b.campaign == 0 {
                    matching_organic.push((id, strong));
                } else {
                    let rank = campaigns.rank((b.campaign, id));
                    let visible_rank = rank - excluded.partition_point(|&h| h < rank);
                    matching_campaigns.push((visible_rank, id));
                }
            }
        }

        let mut editorial = Vec::new();
        if count > 0 {
            let rotation =
                ((u128::from(bucket) * EDITORIAL_LIMIT as u128) % count as u128) as usize;
            matching_campaigns.sort_unstable_by_key(|&(rank, id)| {
                ((rank + count - rotation) % count, id)
            });
            editorial.extend(
                matching_campaigns
                    .into_iter()
                    .take(EDITORIAL_LIMIT / 2)
                    .map(|(_, id)| id),
            );

            let mut start = rotation;
            for &h in &excluded {
                if h > start {
                    break;
                }
                start += 1;
            }
            let key = campaigns.at(start);
            let extra: Vec<_> = campaigns
                .iter(Some(key))
                .chain(campaigns.iter(None))
                .take(campaigns.len())
                .map(|(_, id)| id)
                .filter(|&id| allowed(id) && !editorial.contains(&id))
                .take(count.min(EDITORIAL_LIMIT) - editorial.len())
                .collect();
            editorial.extend(extra);
        }

        let slots = MAX_CANDIDATES - editorial.len();
        let mut organic = Vec::new();
        let pivot = self.public.extremes.map(|(lo, hi)| {
            lo + ((u128::from(bucket) * u128::from(WALK_STRIDE)) % u128::from(hi - lo + 1)) as u64
        });
        if let Some(pivot) = pivot {
            // SQL strong_after/strong_before, then matched_after/before.
            // The input is sorted by stable ID, and the same raw public
            // pivot applies to both pools.
            let split = matching_organic.partition_point(|&(id, _)| id < pivot);
            let rotated = || {
                matching_organic[split..]
                    .iter()
                    .chain(matching_organic[..split].iter())
                    .copied()
            };
            organic.extend(
                rotated()
                    .filter(|&(_, strong)| strong)
                    .map(|(id, _)| id)
                    .take(slots / 4),
            );
            let extra: Vec<_> = rotated()
                .map(|(id, _)| id)
                .filter(|id| !organic.contains(id))
                .take(slots / 2 - organic.len())
                .collect();
            organic.extend(extra);
        }
        let newest: Vec<_> = recent
            .iter(None)
            .map(|key| key.0 .1)
            .filter(|&id| allowed(id) && !organic.contains(&id))
            .take(slots / 4)
            .collect();
        organic.extend(newest);
        if let Some(pivot) = pivot
            && walk.len() > 0
        {
            let extra: Vec<_> = walk
                .iter(Some(pivot))
                .chain(walk.iter(None))
                .take(walk.len())
                .filter(|&id| allowed(id) && !organic.contains(&id))
                .take(slots - organic.len())
                .collect();
            organic.extend(extra);
        }
        (editorial, organic)
    }
}

#[cfg(test)]
mod tests;
