//! Evidence-only stable-ID sorted blocks. Not connected to Cache or HTTP.
//! Immutable shared leaves; a generation clones the directory and touched
//! leaves, not all entries. No dependency or production selector change.
use super::model::{Book, EDITORIAL_LIMIT, MAX_CANDIDATES, WALK_STRIDE};
use std::cmp::{Ordering, Reverse};
use std::mem::size_of;
use std::sync::Arc;

const CAP: usize = 256;
const MIN: usize = CAP / 2;

#[derive(Default, Debug)]
struct Work {
    // Includes touched entries even when Arc is already exclusive, and
    // redistribution copies. Conservative work proxy, not allocator bytes.
    touched: usize,
    directory: usize,
}

#[derive(Clone)]
struct Blocks<T: Copy + Ord> {
    leaves: Vec<Arc<Vec<T>>>,
    starts: Vec<usize>,
    len: usize,
}

impl<T: Copy + Ord> Blocks<T> {
    fn build(mut values: Vec<T>) -> Self {
        values.sort_unstable();
        assert!(values.windows(2).all(|p| p[0] < p[1]));
        let mut result = Self {
            leaves: values.chunks(CAP).map(|p| Arc::new(p.to_vec())).collect(),
            starts: Vec::new(),
            len: 0,
        };
        result.finish();
        result
    }

    fn finish(&mut self) {
        self.starts.clear();
        let mut total = 0;
        for leaf in &mut self.leaves {
            // Only unique (new or touched) leaves can be compacted without
            // copying an otherwise shared immutable block.
            if let Some(values) = Arc::get_mut(leaf) {
                values.shrink_to_fit();
            }
            self.starts.push(total);
            total += leaf.len();
        }
        self.leaves.shrink_to_fit();
        self.starts.shrink_to_fit();
        self.len = total;
    }

    fn leaf(&self, key: T) -> usize {
        self.leaves.partition_point(|v| *v.last().unwrap() < key)
            .min(self.leaves.len().saturating_sub(1))
    }

    fn get(&self, key: T) -> Option<T> {
        let v = self.leaves.get(self.leaf(key))?;
        v.binary_search(&key).ok().map(|i| v[i])
    }

    fn replace_same_key(&mut self, value: T, work: &mut Work) {
        let i = self.leaf(value);
        let p = self.leaves[i].binary_search(&value).unwrap();
        work.touched += self.leaves[i].len();
        Arc::make_mut(&mut self.leaves[i])[p] = value;
    }

    fn rank(&self, key: T) -> usize {
        if self.leaves.is_empty() {
            return 0;
        }
        let i = self.leaf(key);
        self.starts[i] + self.leaves[i].partition_point(|v| *v < key)
    }

    fn at(&self, rank: usize) -> T {
        assert!(rank < self.len);
        let i = self.starts.partition_point(|&start| start <= rank) - 1;
        self.leaves[i][rank - self.starts[i]]
    }

    fn insert(&mut self, value: T, work: &mut Work) {
        if self.leaves.is_empty() {
            self.leaves.push(Arc::new(vec![value]));
            work.touched += 1;
            return;
        }
        let i = self.leaf(value);
        let p = self.leaves[i].binary_search(&value).unwrap_err();
        work.touched += self.leaves[i].len() + 1;
        let leaf = Arc::make_mut(&mut self.leaves[i]);
        leaf.insert(p, value);
        if leaf.len() > CAP {
            let second = leaf.split_off(MIN);
            work.touched += second.len();
            self.leaves.insert(i + 1, Arc::new(second));
        }
    }

    fn remove(&mut self, value: T, work: &mut Work) {
        let i = self.leaf(value);
        let p = self.leaves[i].binary_search(&value).unwrap();
        work.touched += self.leaves[i].len();
        let leaf = Arc::make_mut(&mut self.leaves[i]);
        leaf.remove(p);
        if leaf.is_empty() {
            self.leaves.remove(i);
            return;
        }
        if leaf.len() >= MIN || self.leaves.len() == 1 {
            return;
        }
        // Rebalance only adjacent leaves. No catalogue-sized movement of
        // entries. Directory pointer shifts are still O(number of blocks).
        let j = if i == 0 { 0 } else { i - 1 };
        let mut merged = Vec::with_capacity(self.leaves[j].len() + self.leaves[j+1].len());
        merged.extend_from_slice(&self.leaves[j]);
        merged.extend_from_slice(&self.leaves[j+1]);
        work.touched += merged.len();
        self.leaves.remove(j + 1);
        if merged.len() > CAP {
            let second = merged.split_off(merged.len()/2);
            work.touched += second.len();
            self.leaves.insert(j + 1, Arc::new(second));
        }
        self.leaves[j] = Arc::new(merged);
    }

    fn bytes(&self) -> usize {
        self.leaves.capacity() * size_of::<Arc<Vec<T>>>()
            + self.starts.capacity() * size_of::<usize>()
            + self.leaves.iter().map(|v| {
                v.capacity() * size_of::<T>() + size_of::<Vec<T>>() + 2*size_of::<usize>()
            }).sum::<usize>()
    }

    fn directory(&self) -> usize {
        self.leaves.len() + self.starts.len()
    }

    fn check(&self) {
        assert_eq!(self.starts.len(), self.leaves.len());
        let mut n = 0;
        for (i, leaf) in self.leaves.iter().enumerate() {
            assert_eq!(self.starts[i], n);
            assert!(!leaf.is_empty() && leaf.len() <= CAP);
            assert!(leaf.windows(2).all(|p| p[0] < p[1]));
            if i > 0 {
                assert!(self.leaves[i-1].last().unwrap() < leaf.first().unwrap());
            }
            n += leaf.len();
        }
        assert_eq!(self.len,n);
    }
}

// Order and identity of source records depend only on the stable Book ID.
#[derive(Clone, Copy)]
struct Entry(Book);
impl PartialEq for Entry {
    fn eq(&self, other: &Self) -> bool { self.0.id == other.0.id }
}
impl Eq for Entry {}
impl PartialOrd for Entry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> { Some(self.cmp(other)) }
}
impl Ord for Entry {
    fn cmp(&self, other: &Self) -> Ordering { self.0.id.cmp(&other.0.id) }
}

fn entry_key(id: u64) -> Entry {
    Entry(Book { id, created: 0, campaign: 0, tier: 0, audience: 0,
                 public: false, pending_deletion: false })
}

#[derive(Clone)]
struct Tier {
    recent: Blocks<Reverse<(u64,u64)>>,
    walk: Blocks<u64>,
    campaigns: Blocks<(u64,u64)>,
}

impl Tier {
    fn build(books: &[Book], level: u8) -> Self {
        let mut recent = Vec::new();
        let mut walk = Vec::new();
        let mut campaigns = Vec::new();
        for &b in books.iter().filter(|b| b.eligible(level)) {
            if b.campaign == 0 {
                recent.push(Reverse((b.created,b.id)));
                walk.push(b.id);
            } else {
                campaigns.push((b.campaign,b.id));
            }
        }
        Self { recent: Blocks::build(recent), walk: Blocks::build(walk),
               campaigns: Blocks::build(campaigns) }
    }

    fn add(&mut self, b: Book, w: &mut Work) {
        if b.campaign == 0 {
            self.recent.insert(Reverse((b.created,b.id)),w);
            self.walk.insert(b.id,w);
        } else {
            self.campaigns.insert((b.campaign,b.id),w);
        }
    }

    fn remove(&mut self, b: Book, w: &mut Work) {
        if b.campaign == 0 {
            self.recent.remove(Reverse((b.created,b.id)),w);
            self.walk.remove(b.id,w);
        } else {
            self.campaigns.remove((b.campaign,b.id),w);
        }
    }

    fn finish(&mut self) {
        self.recent.finish();
        self.walk.finish();
        self.campaigns.finish();
    }

    fn bytes(&self) -> usize {
        self.recent.bytes()+self.walk.bytes()+self.campaigns.bytes()
    }

    fn directory(&self) -> usize {
        self.recent.directory()+self.walk.directory()+self.campaigns.directory()
    }

    fn check(&self) {
        self.recent.check();
        self.walk.check();
        self.campaigns.check();
    }
}

#[derive(Clone)]
struct BlockIndex {
    source: Blocks<Entry>,
    public: Blocks<u64>,
    tiers: [Tier;3],
}

impl BlockIndex {
    fn build(books: &[Book]) -> Self {
        assert!(books.iter().all(|b| b.id>0));
        Self {
            source: Blocks::build(books.iter().copied().map(Entry).collect()),
            public: Blocks::build(books.iter().filter(|b| b.public).map(|b| b.id).collect()),
            tiers: std::array::from_fn(|level| Tier::build(books,level as u8)),
        }
    }

    fn bytes(&self) -> usize {
        self.source.bytes()+self.public.bytes()+self.tiers.iter().map(Tier::bytes).sum::<usize>()
    }

    fn check(&self) {
        self.source.check();
        self.public.check();
        for tier in &self.tiers { tier.check(); }
    }

    fn updated(&self, changes: &[(u64,Option<Book>)]) -> (Self,Work) {
        assert!(changes.len() <= 1024);
        assert!(changes.windows(2).all(|p| p[0].0 < p[1].0));
        let mut work = Work {
            directory: self.source.directory()+self.public.directory()
                +self.tiers.iter().map(Tier::directory).sum::<usize>(),
            ..Work::default()
        };
        let mut next = self.clone();
        for &(id, new) in changes {
            assert!(id>0);
            if let Some(Entry(old)) = next.source.get(entry_key(id)) {
                next.source.remove(Entry(old),&mut work);
                if old.public { next.public.remove(id,&mut work); }
                for level in 0..3 {
                    if old.eligible(level as u8) {
                        next.tiers[level].remove(old,&mut work);
                    }
                }
            }
            if let Some(b) = new {
                assert_eq!(id,b.id);
                next.source.insert(Entry(b),&mut work);
                if b.public { next.public.insert(id,&mut work); }
                for level in 0..3 {
                    if b.eligible(level as u8) {
                        next.tiers[level].add(b,&mut work);
                    }
                }
            }
        }
        next.source.finish();
        next.public.finish();
        for tier in &mut next.tiers { tier.finish(); }
        (next,work)
    }

    fn select(&self, level: usize, bucket: u64, hidden: &[u64],
              valid: bool, all_hidden: bool) -> (Vec<u64>,Vec<u64>) {
        if !valid || all_hidden { return (Vec::new(),Vec::new()); }
        let tier = &self.tiers[level];
        let allowed = |id: u64| hidden.binary_search(&id).is_err();
        let mut excluded = Vec::new();
        for &id in hidden {
            if let Some(Entry(b)) = self.source.get(entry_key(id)) {
                if b.campaign!=0 && b.eligible(level as u8) {
                    let key = (b.campaign,id);
                    assert!(tier.campaigns.get(key).is_some());
                    excluded.push(tier.campaigns.rank(key));
                }
            }
        }
        excluded.sort_unstable();
        excluded.dedup();
        let count = tier.campaigns.len-excluded.len();
        let mut editorial = Vec::new();
        if count>0 {
            let mut start = ((u128::from(bucket)*EDITORIAL_LIMIT as u128)%count as u128) as usize;
            for &h in &excluded {
                if h>start { break; }
                start+=1;
            }
            let target = count.min(EDITORIAL_LIMIT);
            while editorial.len()<target {
                if excluded.binary_search(&start).is_err() {
                    editorial.push(tier.campaigns.at(start).1);
                }
                start=(start+1)%tier.campaigns.len;
            }
        }
        let slots = MAX_CANDIDATES-editorial.len();
        let mut organic: Vec<_> = (0..tier.recent.len)
            .map(|r| tier.recent.at(r).0.1)
            .filter(|&id| allowed(id)).take(slots/4).collect();
        if self.public.len>0 && tier.walk.len>0 {
            let lo=self.public.at(0);
            let hi=self.public.at(self.public.len-1);
            let pivot=lo+((u128::from(bucket)*u128::from(WALK_STRIDE))
                          %u128::from(hi-lo+1)) as u64;
            let split=tier.walk.rank(pivot);
            let extra: Vec<_> = (split..tier.walk.len).chain(0..split)
                .map(|r| tier.walk.at(r))
                .filter(|&id| allowed(id) && !organic.contains(&id))
                .take(slots-organic.len()).collect();
            organic.extend(extra);
        }
        (editorial,organic)
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod tiered;

#[cfg(test)]
mod journal;
