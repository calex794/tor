//! Evidence only: store each eligible key once, in its minimum access tier.
//! Merge at most three sorted immutable block indexes. No HTTP/cache change.
use super::*;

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

#[derive(Clone)]
pub(super) struct TieredIndex {
    pub(super) source: Blocks<Entry>,
    pub(super) public: Blocks<u64>,
    pub(super) tiers: [Tier; 3],
}

pub(super) fn min_tier(book: Book) -> Option<usize> {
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
        Self {
            source: Blocks::build(books.iter().copied().map(Entry).collect()),
            public: Blocks::build(books.iter().filter(|b| b.public).map(|b| b.id).collect()),
            tiers,
        }
    }

    pub(super) fn bytes(&self) -> usize {
        self.source.bytes() + self.public.bytes()
            + self.tiers.iter().map(Tier::bytes).sum::<usize>()
    }

    pub(super) fn check(&self) {
        self.source.check();
        self.public.check();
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

    pub(super) fn updated(&self, changes: &[(u64, Option<Book>)]) -> (Self, Work) {
        assert!(changes.len() <= 1024);
        assert!(changes.windows(2).all(|p| p[0].0 < p[1].0));
        let mut work = Work {
            directory: self.source.directory() + self.public.directory()
                + self.tiers.iter().map(Tier::directory).sum::<usize>(),
            ..Work::default()
        };
        let mut next = self.clone();
        for &(id, new) in changes {
            assert!(id > 0);
            if let Some(Entry(old)) = next.source.get(entry_key(id)) {
                next.source.remove(Entry(old), &mut work);
                if old.public {
                    next.public.remove(id, &mut work);
                }
                if let Some(level) = min_tier(old) {
                    next.tiers[level].remove(old, &mut work);
                }
            }
            if let Some(b) = new {
                assert_eq!(b.id, id);
                next.source.insert(Entry(b), &mut work);
                if b.public {
                    next.public.insert(id, &mut work);
                }
                if let Some(level) = min_tier(b) {
                    next.tiers[level].add(b, &mut work);
                }
            }
        }
        next.source.finish();
        next.public.finish();
        for tier in &mut next.tiers {
            tier.finish();
        }
        (next, work)
    }

    pub(super) fn select(
        &self, level: usize, bucket: u64, hidden: &[u64],
        valid: bool, all_hidden: bool,
    ) -> (Vec<u64>, Vec<u64>) {
        if !valid || all_hidden {
            return (Vec::new(), Vec::new());
        }
        let campaigns = Union::new(std::array::from_fn(|i| &self.tiers[i].campaigns), level);
        let recent = Union::new(std::array::from_fn(|i| &self.tiers[i].recent), level);
        let walk = Union::new(std::array::from_fn(|i| &self.tiers[i].walk), level);
        let allowed = |id: u64| hidden.binary_search(&id).is_err();
        let mut excluded = Vec::new();
        for &id in hidden {
            if let Some(Entry(b)) = self.source.get(entry_key(id))
                && b.campaign != 0 && b.eligible(level as u8)
            {
                let key = (b.campaign, id);
                assert!(self.tiers[usize::from(b.tier)].campaigns.get(key).is_some());
                excluded.push(campaigns.rank(key));
            }
        }
        excluded.sort_unstable();
        excluded.dedup();
        let count = campaigns.len() - excluded.len();
        let mut editorial = Vec::new();
        if count > 0 {
            let mut start = ((u128::from(bucket) * EDITORIAL_LIMIT as u128)
                % count as u128) as usize;
            for &h in &excluded {
                if h > start {
                    break;
                }
                start += 1;
            }
            let key = campaigns.at(start);
            editorial = campaigns.iter(Some(key)).chain(campaigns.iter(None))
                .take(campaigns.len()).map(|(_, id)| id).filter(|&id| allowed(id))
                .take(count.min(EDITORIAL_LIMIT)).collect();
        }
        let slots = MAX_CANDIDATES - editorial.len();
        let mut organic: Vec<_> = recent.iter(None).map(|key| key.0.1)
            .filter(|&id| allowed(id)).take(slots / 4).collect();
        if self.public.len > 0 && walk.len() > 0 {
            let lo = self.public.at(0);
            let hi = self.public.at(self.public.len - 1);
            let pivot = lo + ((u128::from(bucket) * u128::from(WALK_STRIDE))
                % u128::from(hi - lo + 1)) as u64;
            let extra: Vec<_> = walk.iter(Some(pivot)).chain(walk.iter(None))
                .take(walk.len()).filter(|&id| allowed(id) && !organic.contains(&id))
                .take(slots - organic.len()).collect();
            organic.extend(extra);
        }
        (editorial, organic)
    }
}

#[cfg(test)]
mod tests;
