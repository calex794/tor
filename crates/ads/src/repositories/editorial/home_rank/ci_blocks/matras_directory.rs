//! Diagnostic only: a persistent, order-statistic directory of immutable leaves.
//! Inspired by Matras read views and path copying, not a port of its allocator.
//! Compare the actual flat Blocks implementation. No serving path uses this.
use super::{Blocks, CAP, Work};
use std::collections::{BTreeSet, HashSet};
use std::fmt::Debug;
use std::hint::black_box;
use std::mem::size_of;
use std::sync::Arc;
use std::time::Instant;

type Link<T> = Arc<Node<T>>;

struct Node<T> {
    len: usize,
    height: usize,
    // Logical single-tree bytes, including this counter. No per-update walk.
    logical_bytes: usize,
    max: T,
    kind: Kind<T>,
}

enum Kind<T> {
    Leaf(Box<[T]>),
    Branch(Link<T>, Link<T>),
}

#[derive(Default)]
struct Copies {
    nodes: usize,
    entries: usize,
}

impl<T: Copy + Ord> Node<T> {
    fn leaf(values: Vec<T>, copies: &mut Copies) -> Link<T> {
        let max = *values.last().expect("nonempty leaf");
        assert!(values.len() <= CAP);
        copies.nodes += 1;
        Arc::new(Self {
            len: values.len(),
            height: 1,
            logical_bytes: size_of::<Self>() + 2 * size_of::<usize>() + values.len() * size_of::<T>(),
            max,
            kind: Kind::Leaf(values.into_boxed_slice()),
        })
    }

    fn branch(left: Link<T>, right: Link<T>, copies: &mut Copies) -> Link<T> {
        copies.nodes += 1;
        Arc::new(Self {
            len: left.len + right.len,
            height: left.height.max(right.height) + 1,
            logical_bytes: size_of::<Self>() + 2 * size_of::<usize>() + left.logical_bytes + right.logical_bytes,
            max: right.max,
            kind: Kind::Branch(left, right),
        })
    }

    fn children(&self) -> (&Link<T>, &Link<T>) {
        match &self.kind {
            Kind::Branch(left, right) => (left, right),
            Kind::Leaf(_) => unreachable!("a tall node has children"),
        }
    }

    fn balance(left: Link<T>, right: Link<T>, c: &mut Copies) -> Link<T> {
        if left.height > right.height + 1 {
            let (a, b) = left.children();
            if a.height >= b.height {
                let r = Self::branch(b.clone(), right, c);
                return Self::branch(a.clone(), r, c);
            }
            let (b1, b2) = b.children();
            let l = Self::branch(a.clone(), b1.clone(), c);
            let r = Self::branch(b2.clone(), right, c);
            return Self::branch(l, r, c);
        }
        if right.height > left.height + 1 {
            let (a, b) = right.children();
            if b.height >= a.height {
                let l = Self::branch(left, a.clone(), c);
                return Self::branch(l, b.clone(), c);
            }
            let (a1, a2) = a.children();
            let l = Self::branch(left, a1.clone(), c);
            let r = Self::branch(a2.clone(), b.clone(), c);
            return Self::branch(l, r, c);
        }
        Self::branch(left, right, c)
    }

    // AVL join, including unequal heights after leaf removal/coalescence.
    // Rebuild only the boundary path; all other subtrees remain shared.
    fn join(left: Link<T>, right: Link<T>, c: &mut Copies) -> Link<T> {
        if left.height > right.height + 1 {
            let (a, b) = left.children();
            let r = Self::join(b.clone(), right, c);
            return Self::balance(a.clone(), r, c);
        }
        if right.height > left.height + 1 {
            let (a, b) = right.children();
            let l = Self::join(left, a.clone(), c);
            return Self::balance(l, b.clone(), c);
        }
        Self::branch(left, right, c)
    }

    fn build(values: &[T], c: &mut Copies) -> Link<T> {
        if values.len() <= CAP {
            return Self::leaf(values.to_vec(), c);
        }
        let split = (values.len().div_ceil(CAP) / 2) * CAP;
        let l = Self::build(&values[..split], c);
        let r = Self::build(&values[split..], c);
        Self::branch(l, r, c)
    }

    fn edit(node: &Link<T>, key: T, insert: bool, c: &mut Copies) -> Option<Link<T>> {
        match &node.kind {
            Kind::Leaf(values) => {
                let p = if insert {
                    values.binary_search(&key).err().expect("unique key")
                } else {
                    values.binary_search(&key).ok().expect("present key")
                };
                c.entries += values.len();
                let mut next = values.to_vec();
                if insert {
                    next.insert(p, key);
                } else {
                    next.remove(p);
                }
                if next.is_empty() {
                    return None;
                }
                if next.len() > CAP {
                    let right = next.split_off(CAP / 2);
                    c.entries += right.len();
                    let l = Self::leaf(next, c);
                    let r = Self::leaf(right, c);
                    return Some(Self::branch(l, r, c));
                }
                Some(Self::leaf(next, c))
            }
            Kind::Branch(left, right) => {
                let (l, r) = if key <= left.max {
                    (Self::edit(left, key, insert, c), Some(right.clone()))
                } else {
                    (Some(left.clone()), Self::edit(right, key, insert, c))
                };
                match (l, r) {
                    (None, r) => r,
                    (l, None) => l,
                    (Some(l), Some(r)) => {
                        // Coalesce local siblings when possible. This is not
                        // a strict minimum-fill B+ tree; report leaf occupancy.
                        if !insert {
                            if let (Kind::Leaf(a), Kind::Leaf(b)) = (&l.kind, &r.kind) {
                                if a.len() + b.len() <= CAP {
                                    c.entries += a.len() + b.len();
                                    let mut values = a.to_vec();
                                    values.extend_from_slice(b);
                                    return Some(Self::leaf(values, c));
                                }
                            }
                        }
                        Some(Self::join(l, r, c))
                    }
                }
            }
        }
    }

    fn rank(&self, key: T) -> usize {
        match &self.kind {
            Kind::Leaf(values) => values.partition_point(|v| *v < key),
            Kind::Branch(left, right) => {
                if key <= left.max {
                    left.rank(key)
                } else {
                    left.len + right.rank(key)
                }
            }
        }
    }

    fn get(&self, key: T) -> Option<T> {
        match &self.kind {
            Kind::Leaf(values) => values.binary_search(&key).ok().map(|i| values[i]),
            Kind::Branch(left, right) => {
                if key <= left.max {
                    left.get(key)
                } else {
                    right.get(key)
                }
            }
        }
    }

    fn at(&self, rank: usize) -> T {
        assert!(rank < self.len);
        match &self.kind {
            Kind::Leaf(values) => values[rank],
            Kind::Branch(left, right) => {
                if rank < left.len {
                    left.at(rank)
                } else {
                    right.at(rank - left.len)
                }
            }
        }
    }

    // Check every node and leaf, preserving exact sorted output.
    fn check(&self, output: &mut Vec<T>) -> usize {
        let before = output.len();
        let leaves = match &self.kind {
            Kind::Leaf(values) => {
                assert_eq!(self.height, 1);
                assert!(!values.is_empty() && values.len() <= CAP);
                assert!(values.windows(2).all(|p| p[0] < p[1]));
                output.extend_from_slice(values);
                1
            }
            Kind::Branch(left, right) => {
                assert!(left.height.abs_diff(right.height) <= 1);
                assert_eq!(self.height, left.height.max(right.height) + 1);
                left.check(output) + right.check(output)
            }
        };
        assert_eq!(output.len() - before, self.len);
        assert!(output.last() == Some(&self.max));
        leaves
    }

    fn bytes(node: &Link<T>, seen: &mut HashSet<usize>) -> usize {
        if !seen.insert(Arc::as_ptr(node) as usize) {
            return 0;
        }
        // Modelled payload + Arc counters, not allocator accounting or RSS.
        size_of::<Self>() + 2 * size_of::<usize>()
            + match &node.kind {
                Kind::Leaf(values) => values.len() * size_of::<T>(),
                Kind::Branch(left, right) => Self::bytes(left, seen) + Self::bytes(right, seen),
            }
    }
}

#[derive(Clone)]
struct Tree<T> {
    root: Option<Link<T>>,
}

impl<T: Copy + Ord> Tree<T> {
    fn build(mut values: Vec<T>) -> Self {
        values.sort_unstable();
        assert!(values.windows(2).all(|p| p[0] < p[1]));
        let mut c = Copies::default();
        Self {
            root: (!values.is_empty()).then(|| Node::build(&values, &mut c)),
        }
    }

    fn edit(&mut self, key: T, insert: bool, c: &mut Copies) {
        self.root = match &self.root {
            Some(root) => Node::edit(root, key, insert, c),
            None => {
                assert!(insert);
                Some(Node::leaf(vec![key], c))
            }
        };
    }

    fn len(&self) -> usize {
        self.root.as_ref().map_or(0, |v| v.len)
    }

    fn height(&self) -> usize {
        self.root.as_ref().map_or(0, |v| v.height)
    }

    fn rank(&self, key: T) -> usize {
        self.root.as_ref().map_or(0, |v| v.rank(key))
    }

    fn get(&self, key: T) -> Option<T> {
        self.root.as_ref().and_then(|v| v.get(key))
    }

    fn at(&self, rank: usize) -> T {
        self.root.as_ref().expect("nonempty tree").at(rank)
    }

    fn check(&self, expected: &[T]) -> usize {
        let mut actual = Vec::with_capacity(expected.len());
        let leaves = self.root.as_ref().map_or(0, |v| v.check(&mut actual));
        assert!(actual == expected);
        // Independent traversal also detects accidental aliases within one tree.
        assert_eq!(self.logical_bytes(), self.bytes(&mut HashSet::new()));
        leaves
    }

    fn logical_bytes(&self) -> usize {
        self.root.as_ref().map_or(0, |v| v.logical_bytes)
    }

    fn bytes(&self, seen: &mut HashSet<usize>) -> usize {
        self.root.as_ref().map_or(0, |v| Node::bytes(v, seen))
    }
}

// Count shared leaves once across retained generations in the actual Blocks.
fn flat_bytes<T: Copy + Ord>(flat: &Blocks<T>, seen: &mut HashSet<usize>) -> usize {
    flat.leaves.capacity() * size_of::<Arc<Vec<T>>>()
        + flat.starts.capacity() * size_of::<usize>()
        + flat.leaves.iter().filter(|v| seen.insert(Arc::as_ptr(v) as usize))
            .map(|v| v.capacity() * size_of::<T>() + size_of::<Vec<T>>() + 2 * size_of::<usize>())
            .sum::<usize>()
}

fn verify<T: Copy + Ord + Debug>(flat: &Blocks<T>, tree: &Tree<T>, expected: &[T], extra: &[T]) -> usize {
    flat.check();
    assert_eq!(flat.len, expected.len());
    assert_eq!(tree.len(), expected.len());
    assert!(flat.leaves.iter().flat_map(|v| v.iter()).copied().eq(expected.iter().copied()));
    let leaves = tree.check(expected);
    for i in 0..expected.len().min(2048) {
        let rank = i * expected.len() / expected.len().min(2048);
        let key = expected[rank];
        assert_eq!(tree.at(rank), key);
        assert_eq!(flat.at(rank), key);
        assert_eq!(tree.rank(key), rank);
        assert_eq!(flat.rank(key), rank);
        assert_eq!(tree.get(key), Some(key));
        assert_eq!(flat.get(key), Some(key));
    }
    for &key in extra {
        let rank = expected.partition_point(|v| *v < key);
        let hit = expected.binary_search(&key).ok().map(|i| expected[i]);
        assert_eq!(tree.rank(key), rank);
        assert_eq!(flat.rank(key), rank);
        assert_eq!(tree.get(key), hit);
        assert_eq!(flat.get(key), hit);
    }
    leaves
}

fn median(values: &mut [u128]) -> u128 {
    values.sort_unstable();
    values[values.len() / 2]
}

fn paired<T: Copy + Ord + Debug>(
    label: &str,
    mut expected: Vec<T>,
    toggle: impl Fn(T) -> T,
    extrema: &[T],
) {
    expected.sort_unstable();
    let n = expected.len();
    let mut flat = Blocks::build(expected.clone());
    let mut tree = Tree::build(expected.clone());
    verify(&flat, &tree, &expected, extrema);
    for (step, batch) in [1, 1, 64, 512, 1024, 1, 1, 1024, 1].into_iter().enumerate() {
        let edits: Vec<_> = (0..batch).map(|i| {
            let old = expected[(i * n / batch + step * 53) % n];
            (old, toggle(old))
        }).collect();
        let removed: BTreeSet<_> = edits.iter().map(|e| e.0).collect();
        assert_eq!(removed.len(), batch);
        assert!(edits.iter().all(|e| expected.binary_search(&e.1).is_err()));
        let mut ft = Vec::new();
        let mut tt = Vec::new();
        let mut next_flat = None;
        let mut next_tree = None;
        for repeat in 0..5 {
            for arm in 0..2 {
                if (arm + repeat) % 2 == 0 {
                    let start = Instant::now();
                    let mut candidate = flat.clone();
                    let mut work = Work { directory: flat.directory(), ..Work::default() };
                    for &(old, new) in &edits {
                        candidate.remove(old, &mut work);
                        candidate.insert(new, &mut work);
                    }
                    candidate.finish();
                    ft.push(start.elapsed().as_nanos());
                    if repeat == 4 {
                        next_flat = Some((candidate, work));
                    } else {
                        black_box(&candidate);
                    }
                } else {
                    let start = Instant::now();
                    let mut candidate = tree.clone();
                    let mut work = Copies::default();
                    for &(old, new) in &edits {
                        candidate.edit(old, false, &mut work);
                        candidate.edit(new, true, &mut work);
                    }
                    tt.push(start.elapsed().as_nanos());
                    if repeat == 4 {
                        next_tree = Some((candidate, work));
                    } else {
                        black_box(&candidate);
                    }
                }
            }
        }
        let (f, fw) = next_flat.unwrap();
        let (t, tw) = next_tree.unwrap();
        // Both retained generations must stay exact. Deletions/missing keys
        // are checked against the independent sorted vector, not either index.
        verify(&flat, &tree, &expected, extrema);
        expected.retain(|v| !removed.contains(v));
        expected.extend(edits.iter().map(|e| e.1));
        expected.sort_unstable();
        let probes: Vec<_> = edits.iter().flat_map(|&(a, b)| [a, b]).chain(extrema.iter().copied()).collect();
        let leaves = verify(&f, &t, &expected, &probes);
        let mut fs = HashSet::new();
        let fp = flat_bytes(&flat, &mut fs) + flat_bytes(&f, &mut fs);
        let mut ts = HashSet::new();
        let tp = tree.bytes(&mut ts) + t.bytes(&mut ts);
        let fb = flat_bytes(&f, &mut HashSet::new());
        let tb = t.bytes(&mut HashSet::new());
        println!(
            "HOME_MATRAS_DELTA books={n} key={label} step={step} batch={batch} flat_ns={} tree_ns={} flat_touched={} flat_directory={} tree_entry_copies={} tree_nodes={} tree_height={} tree_leaves={leaves} flat_bytes={fb} tree_bytes={tb} flat_pair_bytes={fp} tree_pair_bytes={tp}",
            median(&mut ft), median(&mut tt), fw.touched, fw.directory,
            tw.entries, tw.nodes, t.height()
        );
        // Structural screening: copying a single path is bounded by tree
        // height. This is deliberately not a latency or memory acceptance gate.
        if batch == 1 {
            assert!(tw.nodes <= 16 * (tree.height() + t.height() + 1));
        }
        flat = f;
        tree = t;
    }

    let mut ft = Vec::new();
    let mut tt = Vec::new();
    for repeat in 0..5 {
        for arm in 0..2 {
            let start = Instant::now();
            let use_flat = (repeat + arm) % 2 == 0;
            for i in 0..4096 {
                let rank = (i * 7919) % n;
                let key = expected[rank];
                if use_flat {
                    black_box((flat.rank(key), flat.at(rank), flat.get(key)));
                } else {
                    black_box((tree.rank(key), tree.at(rank), tree.get(key)));
                }
            }
            let elapsed = start.elapsed().as_nanos() / 4096;
            if use_flat {
                ft.push(elapsed);
            } else {
                tt.push(elapsed);
            }
        }
    }
    println!("HOME_MATRAS_READ books={n} key={label} flat_ns={} tree_ns={}", median(&mut ft), median(&mut tt));
    println!("HOME_MATRAS_PARITY_OK books={n} key={label}");
}

#[test]
#[ignore = "only exact diagnostic branch"]
fn persistent_directory_parity_and_cost() {
    assert_eq!(std::env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
    assert_eq!(std::env::var("GITHUB_EVENT_NAME").as_deref(), Ok("pull_request"));
    assert_eq!(std::env::var("GITHUB_REPOSITORY").as_deref(), Ok("calex794/tor"));
    assert_eq!(std::env::var("GITHUB_HEAD_REF").as_deref(), Ok("i/tor-home-matras-directory-01"));
    let n: usize = std::env::var("HOME_INDEX_BOOKS").unwrap().parse().unwrap();
    assert!([100_000, 1_000_000].contains(&n));
    let ids: Vec<_> = (1..=n as u64).map(|i| i * 4).collect();
    paired("id", ids.clone(), |x| x ^ 1, &[0, u64::MAX]);
    let dates = ids.into_iter().map(|id| {
        let b = super::tests::book(id);
        std::cmp::Reverse((b.created, id))
    }).collect();
    paired("recent", dates, |std::cmp::Reverse((date, id))| std::cmp::Reverse((date ^ (1 << 20), id)),
           &[std::cmp::Reverse((0, 0)), std::cmp::Reverse((u64::MAX, u64::MAX))]);

    // Repeated splits/joins, collapse to empty, rebuild, and retained views.
    let mut tree = Tree::build(Vec::<u64>::new());
    let mut expected = BTreeSet::new();
    let mut work = Copies::default();
    for i in 0..8192_u64 {
        let key = i.wrapping_mul(7919) % 8192;
        assert!(expected.insert(key));
        tree.edit(key, true, &mut work);
        if i % 127 == 0 {
            tree.check(&expected.iter().copied().collect::<Vec<_>>());
        }
    }
    let old = tree.clone();
    for i in 0..8192_u64 {
        let key = i.wrapping_mul(3571) % 8192;
        assert!(expected.remove(&key));
        tree.edit(key, false, &mut work);
        if i % 127 == 0 {
            tree.check(&expected.iter().copied().collect::<Vec<_>>());
        }
    }
    assert_eq!(tree.len(), 0);
    assert_eq!(tree.rank(1), 0);
    assert_eq!(tree.get(1), None);
    tree.check(&[]);
    old.check(&(0..8192).collect::<Vec<_>>());
    tree.edit(999, true, &mut work);
    tree.check(&[999]);
    println!("HOME_MATRAS_CHURN_OK");
}

#[cfg(test)]
mod batch;
