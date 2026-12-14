//! Evidence only: rewrite stable-ID payloads without a delete/insert pair.
use super::packed::PackedEntry;
use super::*;
use super::super::super::{CAP, Kind, Link, Node};
use std::collections::BTreeSet;

type SourceOp<T> = (T, bool, Option<T>);

impl<T: Copy + Ord> Node<T> {
    fn edit_source(
        node: &Link<T>,
        ops: &[SourceOp<T>],
        c: &mut Copies,
    ) -> Option<Link<T>> {
        if ops.is_empty() {
            return Some(node.clone());
        }
        match &node.kind {
            Kind::Leaf(values) => {
                let mut merged = Vec::with_capacity(values.len() + ops.len());
                let mut i = 0;
                for &(key, was_present, replacement) in ops {
                    while i < values.len() && values[i] < key {
                        merged.push(values[i]);
                        i += 1;
                    }
                    let found = i < values.len() && values[i] == key;
                    assert_eq!(found, was_present, "source key existence mismatch");
                    if found {
                        i += 1;
                    }
                    if let Some(value) = replacement {
                        merged.push(value);
                    }
                }
                merged.extend_from_slice(&values[i..]);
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
                let split = ops.partition_point(|(key, _, _)| *key <= left.max);
                let l = Self::edit_source(left, &ops[..split], c);
                let r = Self::edit_source(right, &ops[split..], c);
                match (l, r) {
                    (None, r) => r,
                    (l, None) => l,
                    (Some(l), Some(r)) => {
                        // Pure payload replacements preserve topology. Only
                        // membership changes can trigger sibling coalescence.
                        if l.len != left.len || r.len != right.len {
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
}

impl<T: Copy + Ord> Tree<T> {
    pub(super) fn apply_source_sorted(
        &self,
        ops: &[SourceOp<T>],
        c: &mut Copies,
    ) -> Self {
        assert!(ops.windows(2).all(|p| p[0].0 < p[1].0));
        for &(key, was_present, replacement) in ops {
            assert!(was_present || replacement.is_some());
            if let Some(value) = replacement {
                assert!(key == value, "replacement changes the stable ID");
            }
        }
        let root = match &self.root {
            Some(root) => Node::edit_source(root, ops, c),
            None => {
                assert!(ops.iter().all(|(_, present, _)| !present));
                let keys: Vec<T> = ops.iter().map(|(_, _, v)| v.unwrap()).collect();
                (!keys.is_empty()).then(|| Node::build(&keys, c))
            }
        };
        Self { root }
    }
}

fn check_entries<E: SourceEntry>(tree: &Tree<E>, expected: &BTreeMap<u64, Book>) {
    tree.check(&expected.values().copied().map(E::from_book).collect::<Vec<_>>());
    assert_eq!(tree.len(), expected.len());
    for (i, (&id, &b)) in expected.iter().enumerate() {
        assert_eq!(fields(tree.at(i).book()), fields(b));
        assert_eq!(fields(tree.get(E::key(id)).unwrap().book()), fields(b));
    }
}

fn source_churn<E: SourceEntry>() {
    let initial: BTreeMap<u64, Book> = (1..=4096).map(|id| (id * 4, book(id * 4))).collect();
    let mut expected = initial.clone();
    let old = Tree::<E>::build(initial.values().copied().map(E::from_book).collect());
    let mut tree = old.clone();
    let mut state = 0x4d41_5452_4153_u64;
    let mut operations = 0;
    for step in 0..128 {
        let mut keys = BTreeSet::new();
        while keys.len() < 64 {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1);
            keys.insert(1 + ((state >> 32) % 20_000));
        }
        let mut edits = Vec::new();
        for id in keys {
            let present = expected.contains_key(&id);
            if present && (id + step) % 3 == 0 {
                expected.remove(&id);
                edits.push((E::key(id), true, None));
            } else {
                let mut b = expected.get(&id).copied().unwrap_or_else(|| book(id));
                b.created = u64::MAX - step;
                b.campaign = id.wrapping_mul(7);
                b.tier = (step % 4) as u8;
                b.public = step % 2 == 0;
                expected.insert(id, b);
                edits.push((E::key(id), present, Some(E::from_book(b))));
            }
        }
        operations += edits.len();
        tree = tree.apply_source_sorted(&edits, &mut Copies::default());
        check_entries(&tree, &expected);
    }
    while !expected.is_empty() {
        let keys: Vec<_> = expected.keys().copied().take(1024).collect();
        let edits: Vec<_> = keys.iter().map(|&id| (E::key(id), true, None)).collect();
        for id in keys {
            assert!(expected.remove(&id).is_some());
        }
        operations += edits.len();
        tree = tree.apply_source_sorted(&edits, &mut Copies::default());
        check_entries(&tree, &expected);
    }
    assert!(tree.root.is_none());
    check_entries(&old, &initial);
    let b = book(7);
    tree = tree.apply_source_sorted(&[(E::key(7), false, Some(E::from_book(b)))], &mut Copies::default());
    expected.insert(7, b);
    check_entries(&tree, &expected);
    let mut c = Copies::default();
    let same = tree.apply_source_sorted(&[], &mut c);
    assert_eq!(c.nodes, 0);
    assert!(std::sync::Arc::ptr_eq(tree.root.as_ref().unwrap(), same.root.as_ref().unwrap()));
    println!("HOME_MATRAS_UPSERT_CHURN_OK entry_bytes={} operations={operations}", std::mem::size_of::<E>());
}

fn verify_both(
    books: &[Book],
    ranked: &RankedIndex,
    flat: &TieredIndex,
    previous: &WholeIndex<PackedEntry>,
    fused: &WholeIndex<PackedEntry>,
) -> usize {
    let a = parity(books, ranked, flat, previous);
    let b = parity(books, ranked, flat, fused);
    assert_eq!(a, b);
    a
}

fn run(label: &str, mut books: Vec<Book>) -> usize {
    let n = books.len();
    let mut ranked = RankedIndex::build(&books);
    let mut flat = TieredIndex::build(&books);
    let mut previous = WholeIndex::<PackedEntry>::build(&books);
    let mut fused = previous.clone();
    let mut cases = verify_both(&books, &ranked, &flat, &previous, &fused);
    let sizes = [1, 1, 64, 512, 1024, 1, 1];
    let mut max_fused = fused.bytes(&mut HashSet::new());
    let mut max_previous = previous.bytes(&mut HashSet::new());
    let mut max_fused_pair = max_fused;
    let mut max_previous_pair = max_previous;
    for step in 0..sizes.len()+4 {
        let edits = if step < sizes.len() {
            changes(&books, sizes[step], step + 1)
        } else if step == sizes.len() {
            let mut first = book(1);
            first.public = true;
            first.campaign = 0;
            let mut last = book(n as u64 * 4 + 100_000);
            last.public = true;
            last.campaign = 0;
            vec![(first.id, Some(first)), (last.id, Some(last))]
        } else if step == sizes.len()+1 {
            vec![(1, None), (n as u64 * 4 + 100_000, None)]
        } else if step == sizes.len()+2 {
            vec![(1, None)] // missing deletion
        } else {
            // Same ID AND all seven fields unchanged. Entry's Ord/Eq alone
            // cannot prove this, so fused mode checks the full payload.
            books.iter().take(64).map(|&b| (b.id, Some(b))).collect()
        };
        let old_expected = baseline(&books, &ranked, 2, 7, &[], true, false);
        let mut times = [Vec::new(), Vec::new()];
        let mut next_a = None;
        let mut next_b = None;
        for repeat in 0..5 {
            for arm in 0..2 {
                let start = Instant::now();
                if (arm + repeat) % 2 == 0 {
                    let result = previous.updated(&edits);
                    times[0].push(start.elapsed().as_nanos());
                    if repeat == 4 { next_a = Some(result); } else { black_box(&result); }
                } else {
                    let result = fused.updated_mode(&edits, true);
                    times[1].push(start.elapsed().as_nanos());
                    if repeat == 4 { next_b = Some(result); } else { black_box(&result); }
                }
            }
        }
        let (a, aw) = next_a.unwrap();
        let (b, bw) = next_b.unwrap();
        check_membership(&books, &flat, &previous);
        check_membership(&books, &flat, &fused);
        assert_eq!(previous.select(2, 7, &[], true, false), old_expected);
        assert_eq!(fused.select(2, 7, &[], true, false), old_expected);
        if step >= sizes.len()+2 {
            assert_eq!(bw.nodes, 0);
            assert_eq!(bw.entries, 0);
            assert!(std::sync::Arc::ptr_eq(fused.source.root.as_ref().unwrap(), b.source.root.as_ref().unwrap()));
        }
        flat = flat.updated(&edits).0;
        apply(&mut books, &edits);
        ranked = RankedIndex::build(&books);
        cases += verify_both(&books, &ranked, &flat, &a, &b);
        let mut sa = HashSet::new();
        let mut sb = HashSet::new();
        let ap = previous.bytes(&mut sa) + a.bytes(&mut sa);
        let bp = fused.bytes(&mut sb) + b.bytes(&mut sb);
        let ab = a.bytes(&mut HashSet::new());
        let bb = b.bytes(&mut HashSet::new());
        max_previous = max_previous.max(ab);
        max_fused = max_fused.max(bb);
        max_previous_pair = max_previous_pair.max(ap);
        max_fused_pair = max_fused_pair.max(bp);
        let [previous_ns, fused_ns] = times.map(|mut times| median(&mut times));
        println!("HOME_MATRAS_UPSERT_UPDATE books={n} fixture={label} step={step} keys={} previous_ns={previous_ns} fused_ns={fused_ns} previous_nodes={} fused_nodes={} previous_entries={} fused_entries={} previous_bytes={ab} fused_bytes={bb} previous_pair_bytes={ap} fused_pair_bytes={bp}",
            edits.len(), aw.nodes, bw.nodes, aw.entries, bw.entries);
        previous = a;
        fused = b;
    }
    println!("HOME_MATRAS_UPSERT_PARITY_OK books={n} fixture={label} cases={cases} max_previous_bytes={max_previous} max_fused_bytes={max_fused} max_previous_pair_bytes={max_previous_pair} max_fused_pair_bytes={max_fused_pair} fused_budget_ok={}", max_fused <= 64 * 1024 * 1024);
    cases
}

#[test]
#[ignore = "only exact diagnostic branch"]
fn fused_source_parity_and_cost() {
    assert_eq!(std::env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
    assert_eq!(std::env::var("GITHUB_EVENT_NAME").as_deref(), Ok("pull_request"));
    assert_eq!(std::env::var("GITHUB_REPOSITORY").as_deref(), Ok("calex794/tor"));
    assert_eq!(std::env::var("GITHUB_HEAD_REF").as_deref(), Ok("i/tor-home-matras-upsert-01"));
    let n: usize = std::env::var("HOME_INDEX_BOOKS").unwrap().parse().unwrap();
    assert!([100_000, 1_000_000].contains(&n));
    source_churn::<Entry>();
    source_churn::<PackedEntry>();
    let balanced: Vec<_> = (1..=n as u64).map(|i| book(i * 4)).collect();
    let mut dense = balanced.clone();
    for b in &mut dense {
        b.tier = 0;
        b.audience = 0;
        b.campaign = 0;
        b.public = true;
        b.pending_deletion = false;
    }
    let mut cases = run("balanced", balanced);
    cases += run("all_basic_organic", dense);
    for sample in [
        Vec::new(),
        (1..=300).map(|id| Book {
            id, created: id, campaign: id + 1000, tier: 0, audience: 0,
            public: true, pending_deletion: false,
        }).collect(),
        (1..=3000).map(|id| Book {
            id, created: 1, campaign: 0, tier: 2, audience: 1,
            public: true, pending_deletion: false,
        }).collect(),
    ] {
        let r = RankedIndex::build(&sample);
        let f = TieredIndex::build(&sample);
        let a = WholeIndex::<PackedEntry>::build(&sample);
        let b = a.updated_mode(&[], true).0;
        cases += verify_both(&sample, &r, &f, &a, &b);
    }
    assert_eq!(cases, 2079);
    println!("HOME_MATRAS_UPSERT_ALL_OK books={n} cases_per_arm={cases}");
}
