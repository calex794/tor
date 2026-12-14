//! Evidence only: share dirty ancestor paths within one immutable batch.
//! Independent Rust implementation, not a port of Tarantool's allocator.
use super::{Blocks, CAP, Copies, Kind, Link, Node, Tree, Work, flat_bytes, median, verify};
use std::cmp::Reverse;
use std::collections::{BTreeSet, HashSet};
use std::fmt::Debug;
use std::hint::black_box;
use std::time::Instant;

impl<T: Copy + Ord> Node<T> {
    // Operations are sorted and unique by key. false removes a present key,
    // true inserts an absent key. Partition by the ORIGINAL separators;
    // a key crossing a leaf boundary is a removal and an insertion.
    fn edit_batch(node: &Link<T>, ops: &[(T, bool)], c: &mut Copies) -> Option<Link<T>> {
        if ops.is_empty() {
            return Some(node.clone());
        }
        match &node.kind {
            Kind::Leaf(values) => {
                let mut merged = Vec::with_capacity(values.len() + ops.len());
                let mut i = 0;
                for &(key, insert) in ops {
                    while i < values.len() && values[i] < key {
                        merged.push(values[i]);
                        i += 1;
                    }
                    if i < values.len() && values[i] == key {
                        assert!(!insert, "inserting an existing key");
                        i += 1;
                    } else {
                        assert!(insert, "removing an absent key");
                        merged.push(key);
                    }
                }
                merged.extend_from_slice(&values[i..]);
                // Conservative input work, same basic unit as sequential
                // edit. Count additional copies for split/rebuild below.
                c.entries += values.len();
                if merged.is_empty() {
                    None
                } else if merged.len() <= CAP {
                    Some(Self::leaf(merged, c))
                } else {
                    c.entries += merged.len();
                    Some(Self::build(&merged, c))
                }
            }
            Kind::Branch(left, right) => {
                let split = ops.partition_point(|(key, _)| *key <= left.max);
                let l = Self::edit_batch(left, &ops[..split], c);
                let r = Self::edit_batch(right, &ops[split..], c);
                match (l, r) {
                    (None, r) => r,
                    (l, None) => l,
                    (Some(l), Some(r)) => {
                        if let (Kind::Leaf(a), Kind::Leaf(b)) = (&l.kind, &r.kind) {
                            if a.len() + b.len() <= CAP {
                                c.entries += a.len() + b.len();
                                let mut values = a.to_vec();
                                values.extend_from_slice(b);
                                return Some(Self::leaf(values, c));
                            }
                        }
                        // A whole subtree can disappear, or a leaf can
                        // split into several leaves. The existing AVL join
                        // handles unequal heights without a full rebuild.
                        Some(Self::join(l, r, c))
                    }
                }
            }
        }
    }
}

impl<T: Copy + Ord> Tree<T> {
    fn apply_sorted(&self, ops: &[(T, bool)], c: &mut Copies) -> Self {
        assert!(ops.windows(2).all(|p| p[0].0 < p[1].0));
        let root = match &self.root {
            Some(root) => Node::edit_batch(root, ops, c),
            None => {
                assert!(ops.iter().all(|(_, insert)| *insert));
                let keys: Vec<T> = ops.iter().map(|(key, _)| *key).collect();
                (!keys.is_empty()).then(|| Node::build(&keys, c))
            }
        };
        Self { root }
    }

    fn replace_batch(&self, edits: &[(T, T)], c: &mut Copies) -> Self {
        // Sorting is deliberately included in measured update time.
        let mut ops = Vec::with_capacity(edits.len() * 2);
        for &(old, new) in edits {
            ops.push((old, false));
            ops.push((new, true));
        }
        ops.sort_unstable_by_key(|op| op.0);
        self.apply_sorted(&ops, c)
    }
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
    let mut sequential = Tree::build(expected.clone());
    let mut grouped = sequential.clone();
    verify(&flat, &sequential, &expected, extrema);
    verify(&flat, &grouped, &expected, extrema);

    let workloads = [
        (1, false), (8, false), (16, false), (32, false), (64, false),
        (512, false), (1024, false), (1024, true), (64, true), (1, false),
    ];
    for (step, (batch, clustered)) in workloads.into_iter().enumerate() {
        let edits: Vec<_> = (0..batch)
            .map(|i| {
                let offset = if clustered { i } else { i * n / batch };
                let old = expected[(offset + step * 379) % n];
                (old, toggle(old))
            })
            .collect();
        let removed: BTreeSet<_> = edits.iter().map(|e| e.0).collect();
        assert_eq!(removed.len(), batch);
        assert!(edits.iter().all(|e| expected.binary_search(&e.1).is_err()));
        let mut timings = [Vec::new(), Vec::new(), Vec::new()];
        let mut next_flat = None;
        let mut next_seq = None;
        let mut next_group = None;

        // Same initial generation and edits; rotate arm order. Keep
        // deallocation of measured result outside the timed interval.
        for repeat in 0..5 {
            for arm in 0..3 {
                let variant = (repeat + arm) % 3;
                let start = Instant::now();
                match variant {
                    0 => {
                        let mut candidate = flat.clone();
                        let mut work = Work {
                            directory: flat.directory(),
                            ..Work::default()
                        };
                        for &(old, new) in &edits {
                            candidate.remove(old, &mut work);
                            candidate.insert(new, &mut work);
                        }
                        candidate.finish();
                        timings[0].push(start.elapsed().as_nanos());
                        if repeat == 4 {
                            next_flat = Some((candidate, work));
                        } else {
                            black_box(&candidate);
                        }
                    }
                    1 => {
                        let mut candidate = sequential.clone();
                        let mut work = Copies::default();
                        for &(old, new) in &edits {
                            candidate.edit(old, false, &mut work);
                            candidate.edit(new, true, &mut work);
                        }
                        timings[1].push(start.elapsed().as_nanos());
                        if repeat == 4 {
                            next_seq = Some((candidate, work));
                        } else {
                            black_box(&candidate);
                        }
                    }
                    _ => {
                        let mut work = Copies::default();
                        let candidate = grouped.replace_batch(&edits, &mut work);
                        timings[2].push(start.elapsed().as_nanos());
                        if repeat == 4 {
                            next_group = Some((candidate, work));
                        } else {
                            black_box(&candidate);
                        }
                    }
                }
            }
        }

        let (f, fw) = next_flat.unwrap();
        let (s, sw) = next_seq.unwrap();
        let (g, gw) = next_group.unwrap();

        // Both prior roots remain live and must retain the old sorted state.
        verify(&flat, &sequential, &expected, extrema);
        verify(&flat, &grouped, &expected, extrema);
        expected.retain(|v| !removed.contains(v));
        expected.extend(edits.iter().map(|e| e.1));
        expected.sort_unstable();
        let probes: Vec<_> = edits.iter()
            .flat_map(|&(a, b)| [a, b])
            .chain(extrema.iter().copied())
            .collect();
        let seq_leaves = verify(&f, &s, &expected, &probes);
        let group_leaves = verify(&f, &g, &expected, &probes);
        let mut fs = HashSet::new();
        let fp = flat_bytes(&flat, &mut fs) + flat_bytes(&f, &mut fs);
        let mut ss = HashSet::new();
        let sp = sequential.bytes(&mut ss) + s.bytes(&mut ss);
        let mut gs = HashSet::new();
        let gp = grouped.bytes(&mut gs) + g.bytes(&mut gs);
        let fb = flat_bytes(&f, &mut HashSet::new());
        let sb = s.bytes(&mut HashSet::new());
        let gb = g.bytes(&mut HashSet::new());
        let [flat_ns, seq_ns, group_ns] = timings.map(|mut times| median(&mut times));
        println!(
            "HOME_MATRAS_BATCH books={n} key={label} step={step} batch={batch} clustered={clustered} flat_ns={flat_ns} seq_ns={seq_ns} group_ns={group_ns} flat_touched={} flat_directory={} seq_nodes={} group_nodes={} seq_entries={} group_entries={} seq_height={} group_height={} seq_leaves={seq_leaves} group_leaves={group_leaves} flat_bytes={fb} seq_bytes={sb} group_bytes={gb} flat_pair_bytes={fp} seq_pair_bytes={sp} group_pair_bytes={gp}",
            fw.touched, fw.directory, sw.nodes, gw.nodes, sw.entries, gw.entries,
            s.height(), g.height()
        );
        flat = f;
        sequential = s;
        grouped = g;
    }

    let mut timings = [Vec::new(), Vec::new(), Vec::new()];
    for repeat in 0..5 {
        for arm in 0..3 {
            let variant = (repeat + arm) % 3;
            let start = Instant::now();
            for i in 0..4096 {
                let rank = (i * 7919) % n;
                let key = expected[rank];
                match variant {
                    0 => black_box((flat.rank(key), flat.at(rank), flat.get(key))),
                    1 => black_box((sequential.rank(key), sequential.at(rank), sequential.get(key))),
                    _ => black_box((grouped.rank(key), grouped.at(rank), grouped.get(key))),
                };
            }
            timings[variant].push(start.elapsed().as_nanos() / 4096);
        }
    }
    let [flat_ns, seq_ns, group_ns] = timings.map(|mut times| median(&mut times));
    println!("HOME_MATRAS_BATCH_READ books={n} key={label} flat_ns={flat_ns} seq_ns={seq_ns} group_ns={group_ns}");
    println!("HOME_MATRAS_BATCH_PARITY_OK books={n} key={label}");
}

fn adversarial() {
    // Remove an entire region (including multiple leaves), add a dense run,
    // preserve a prior root, then remove all keys and rebuild from empty.
    let initial: Vec<u64> = (0..4096).map(|i| i * 4).collect();
    let old = Tree::build(initial.clone());
    let mut tree = old.clone();
    let mut expected: BTreeSet<_> = initial.iter().copied().collect();
    for offset in [0_u64, 1024] {
        let ops: Vec<_> = (offset..offset + 1024).map(|i| (i * 4, false)).collect();
        for &(key, _) in &ops {
            assert!(expected.remove(&key));
        }
        tree = tree.apply_sorted(&ops, &mut Copies::default());
        tree.check(&expected.iter().copied().collect::<Vec<_>>());
    }
    let ops: Vec<_> = (0..1024).map(|i| (i * 4 + 1, true)).collect();
    for &(key, _) in &ops {
        assert!(expected.insert(key));
    }
    tree = tree.apply_sorted(&ops, &mut Copies::default());
    tree.check(&expected.iter().copied().collect::<Vec<_>>());

    let before = tree.clone();
    let same = tree.apply_sorted(&[], &mut Copies::default());
    assert!(std::sync::Arc::ptr_eq(before.root.as_ref().unwrap(), same.root.as_ref().unwrap()));

    // Deterministic mixed churn. Group updates are set toggles, not
    // sequential operations on the same key within one transaction.
    let mut state = 0x4d41_5452_4153_u64;
    for _ in 0..128 {
        let mut keys = BTreeSet::new();
        while keys.len() < 64 {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            keys.insert((state >> 32) % 16384);
        }
        let ops: Vec<_> = keys.into_iter().map(|key| {
            let insert = !expected.contains(&key);
            if insert {
                assert!(expected.insert(key));
            } else {
                assert!(expected.remove(&key));
            }
            (key, insert)
        }).collect();
        tree = tree.apply_sorted(&ops, &mut Copies::default());
        let sorted: Vec<_> = expected.iter().copied().collect();
        tree.check(&sorted);
        for (i, &key) in sorted.iter().enumerate().step_by(97) {
            assert_eq!(tree.at(i), key);
            assert_eq!(tree.rank(key), i);
            assert_eq!(tree.get(key), Some(key));
        }
    }
    while !expected.is_empty() {
        let ops: Vec<_> = expected.iter().take(1024).map(|&key| (key, false)).collect();
        for &(key, _) in &ops {
            assert!(expected.remove(&key));
        }
        tree = tree.apply_sorted(&ops, &mut Copies::default());
        tree.check(&expected.iter().copied().collect::<Vec<_>>());
    }
    assert_eq!(tree.len(), 0);
    assert_eq!(tree.rank(1), 0);
    assert_eq!(tree.get(1), None);
    assert!(tree.root.is_none());
    old.check(&initial);
    let restored = tree.apply_sorted(&[(1, true), (9, true)], &mut Copies::default());
    restored.check(&[1, 9]);
    println!("HOME_MATRAS_BATCH_CHURN_OK");
}

#[test]
#[ignore = "only exact diagnostic branch"]
fn grouped_directory_parity_and_cost() {
    assert_eq!(std::env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
    assert_eq!(std::env::var("GITHUB_EVENT_NAME").as_deref(), Ok("pull_request"));
    assert_eq!(std::env::var("GITHUB_REPOSITORY").as_deref(), Ok("calex794/tor"));
    assert_eq!(
        std::env::var("GITHUB_HEAD_REF").as_deref(),
        Ok("i/tor-home-matras-batch-01")
    );
    let n: usize = std::env::var("HOME_INDEX_BOOKS").unwrap().parse().unwrap();
    assert!([100_000, 1_000_000].contains(&n));
    let ids: Vec<_> = (1..=n as u64).map(|i| i * 4).collect();
    paired("id", ids.clone(), |x| x ^ 1, &[0, u64::MAX]);
    let dates = ids.into_iter().map(|id| {
        let b = super::super::tests::book(id);
        Reverse((b.created, id))
    }).collect();
    paired(
        "recent", dates, |Reverse((date, id))| Reverse((date ^ (1 << 20), id)),
        &[Reverse((0, 0)), Reverse((u64::MAX, u64::MAX))]
    );
    adversarial();
}

#[cfg(test)]
mod whole;
