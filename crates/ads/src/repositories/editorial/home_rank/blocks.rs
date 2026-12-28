//! Stable-ID sorted immutable leaves with bounded local copy-on-write.
use super::model::Book;
use std::cmp::{Ordering, Reverse};
use std::mem::size_of;
use std::sync::Arc;

const CAP: usize = 256;
const MIN: usize = CAP / 2;

#[derive(Default, Debug)]
pub(super) struct Work {
    // Includes touched entries even when Arc is already exclusive, and
    // redistribution copies. Conservative work proxy, not allocator bytes.
    pub(super) touched: usize,
}

#[derive(Clone)]
pub(super) struct Blocks<T: Copy + Ord> {
    pub(super) leaves: Vec<Arc<Vec<T>>>,
    starts: Vec<usize>,
    pub(super) len: usize,
}

impl<T: Copy + Ord> Blocks<T> {
    pub(super) fn build(mut values: Vec<T>) -> Self {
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

    pub(super) fn finish(&mut self) {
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
        self.leaves
            .partition_point(|v| *v.last().unwrap() < key)
            .min(self.leaves.len().saturating_sub(1))
    }

    pub(super) fn get(&self, key: T) -> Option<T> {
        let v = self.leaves.get(self.leaf(key))?;
        v.binary_search(&key).ok().map(|i| v[i])
    }

    // Sorted, final membership changes. Rebuild each affected leaf once,
    // reusing untouched Arcs and finishing the directory only after the batch.
    // None signals that the old index disagrees with a removal.
    pub(super) fn batch(&self, changes: &std::collections::BTreeMap<T, bool>) -> Option<Self> {
        let mut edits = changes
            .iter()
            .map(|(&key, &present)| (key, present))
            .peekable();
        let mut leaves = Vec::with_capacity(self.leaves.len());
        for (i, leaf) in self.leaves.iter().enumerate() {
            let last = *leaf.last()?;
            let in_range = |key| i + 1 == self.leaves.len() || key <= last;
            if !edits.peek().is_some_and(|&(key, _)| in_range(key)) {
                leaves.push(leaf.clone());
                continue;
            }
            let mut merged = Vec::with_capacity(leaf.len());
            let mut rest = leaf.as_slice();
            while let Some((key, present)) = edits.next_if(|&(key, _)| in_range(key)) {
                let n = rest.partition_point(|&v| v < key);
                merged.extend_from_slice(&rest[..n]);
                rest = &rest[n..];
                if rest.first() == Some(&key) {
                    rest = &rest[1..];
                } else if !present {
                    return None;
                }
                if present {
                    merged.push(key);
                }
            }
            merged.extend_from_slice(rest);
            if !merged.is_empty() {
                let width = merged.len().div_ceil(merged.len().div_ceil(CAP));
                leaves.extend(merged.chunks(width).map(|p| Arc::new(p.to_vec())));
            }
        }
        if self.leaves.is_empty() {
            if changes.values().any(|&v| !v) {
                return None;
            }
            return Some(Self::build(changes.keys().copied().collect()));
        }
        let mut next = Self {
            leaves,
            starts: Vec::new(),
            len: 0,
        };
        next.finish();
        Some(next)
    }

    pub(super) fn replace_same_key(&mut self, value: T, work: &mut Work) {
        let i = self.leaf(value);
        let p = self.leaves[i].binary_search(&value).unwrap();
        work.touched += self.leaves[i].len();
        Arc::make_mut(&mut self.leaves[i])[p] = value;
    }

    pub(super) fn rank(&self, key: T) -> usize {
        if self.leaves.is_empty() {
            return 0;
        }
        let i = self.leaf(key);
        self.starts[i] + self.leaves[i].partition_point(|v| *v < key)
    }

    pub(super) fn at(&self, rank: usize) -> T {
        assert!(rank < self.len);
        let i = self.starts.partition_point(|&start| start <= rank) - 1;
        self.leaves[i][rank - self.starts[i]]
    }

    pub(super) fn insert(&mut self, value: T, work: &mut Work) {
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

    pub(super) fn remove(&mut self, value: T, work: &mut Work) {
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
        let mut merged = Vec::with_capacity(self.leaves[j].len() + self.leaves[j + 1].len());
        merged.extend_from_slice(&self.leaves[j]);
        merged.extend_from_slice(&self.leaves[j + 1]);
        work.touched += merged.len();
        self.leaves.remove(j + 1);
        if merged.len() > CAP {
            let second = merged.split_off(merged.len() / 2);
            work.touched += second.len();
            self.leaves.insert(j + 1, Arc::new(second));
        }
        self.leaves[j] = Arc::new(merged);
    }

    pub(super) fn bytes(&self) -> usize {
        self.leaves.capacity() * size_of::<Arc<Vec<T>>>()
            + self.starts.capacity() * size_of::<usize>()
            + self
                .leaves
                .iter()
                .map(|v| {
                    v.capacity() * size_of::<T>() + size_of::<Vec<T>>() + 2 * size_of::<usize>()
                })
                .sum::<usize>()
    }

    #[cfg(test)]
    pub(super) fn check(&self) {
        assert_eq!(self.starts.len(), self.leaves.len());
        let mut n = 0;
        for (i, leaf) in self.leaves.iter().enumerate() {
            assert_eq!(self.starts[i], n);
            assert!(!leaf.is_empty() && leaf.len() <= CAP);
            assert!(leaf.windows(2).all(|p| p[0] < p[1]));
            if i > 0 {
                assert!(self.leaves[i - 1].last().unwrap() < leaf.first().unwrap());
            }
            n += leaf.len();
        }
        assert_eq!(self.len, n);
    }
}

// Order and identity of source records depend only on the stable Book ID.
#[derive(Clone, Copy)]
pub(super) struct Entry(pub(super) Book);
impl PartialEq for Entry {
    fn eq(&self, other: &Self) -> bool {
        self.0.id == other.0.id
    }
}
impl Eq for Entry {}
impl PartialOrd for Entry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Entry {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.id.cmp(&other.0.id)
    }
}

pub(super) fn entry_key(id: u64) -> Entry {
    Entry(Book {
        id,
        created: 0,
        campaign: 0,
        tier: 0,
        audience: 0,
        public: false,
        pending_deletion: false,
    })
}

#[derive(Clone)]
pub(super) struct Tier {
    pub(super) recent: Blocks<Reverse<(u64, u64)>>,
    pub(super) walk: Blocks<u64>,
    pub(super) campaigns: Blocks<(u64, u64)>,
}

impl Tier {
    pub(super) fn add(&mut self, b: Book, w: &mut Work) {
        if b.campaign == 0 {
            self.recent.insert(Reverse((b.created, b.id)), w);
            self.walk.insert(b.id, w);
        } else {
            self.campaigns.insert((b.campaign, b.id), w);
        }
    }

    pub(super) fn remove(&mut self, b: Book, w: &mut Work) {
        if b.campaign == 0 {
            self.recent.remove(Reverse((b.created, b.id)), w);
            self.walk.remove(b.id, w);
        } else {
            self.campaigns.remove((b.campaign, b.id), w);
        }
    }

    pub(super) fn finish(&mut self) {
        self.recent.finish();
        self.walk.finish();
        self.campaigns.finish();
    }

    pub(super) fn bytes(&self) -> usize {
        self.recent.bytes() + self.walk.bytes() + self.campaigns.bytes()
    }

    #[cfg(test)]
    pub(super) fn check(&self) {
        self.recent.check();
        self.walk.check();
        self.campaigns.check();
    }
}
