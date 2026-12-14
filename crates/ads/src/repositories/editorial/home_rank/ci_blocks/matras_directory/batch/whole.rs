//! Evidence-only complete disjoint-tier index using the grouped directory.
//! Original tiered selector contract is retained; dense RankedIndex is the oracle.
use super::{Copies, Tree, flat_bytes, median};
use super::super::super::{Entry, entry_key, EDITORIAL_LIMIT, MAX_CANDIDATES, WALK_STRIDE, Book};
use super::super::super::tiered::{TieredIndex, min_tier};
use super::super::super::tests::{apply, baseline, book, changes};
use super::super::super::super::ranked::RankedIndex;
use std::cmp::Reverse;
use std::collections::{BTreeMap, HashSet};
use std::hint::black_box;
use std::time::Instant;

struct Union<'a, T: Copy + Ord> {
    parts: [Option<&'a Tree<T>>; 3],
}

impl<'a, T: Copy + Ord> Union<'a, T> {
    fn new(parts: [&'a Tree<T>; 3], level: usize) -> Self {
        assert!(level < 3);
        Self {
            parts: std::array::from_fn(|i| (i <= level).then_some(parts[i])),
        }
    }

    fn len(&self) -> usize {
        self.parts.iter().flatten().map(|b| b.len()).sum()
    }

    fn rank(&self, key: T) -> usize {
        self.parts.iter().flatten().map(|b| b.rank(key)).sum()
    }

    // All keys are disjoint. A candidate with combined strict lower rank r
    // is the exact r-th key. Search each constituent, not the full catalogue.
    fn at(&self, rank: usize) -> T {
        assert!(rank < self.len());
        for part in self.parts.iter().flatten() {
            let (mut lo, mut hi) = (0, part.len());
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                let key = part.at(mid);
                if self.rank(key) < rank {
                    lo = mid + 1;
                } else {
                    hi = mid;
                }
            }
            if lo < part.len() {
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
            self.parts[i].and_then(|b| (positions[i] < b.len()).then(|| b.at(positions[i])))
        });
        Cursor {
            parts: self.parts,
            positions,
            heads,
        }
    }
}

struct Cursor<'a, T: Copy + Ord> {
    parts: [Option<&'a Tree<T>>; 3],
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
        self.heads[i] = (self.positions[i] < part.len()).then(|| part.at(self.positions[i]));
        Some(key)
    }
}


#[derive(Clone)]
struct TreeTier {
    recent: Tree<Reverse<(u64, u64)>>,
    walk: Tree<u64>,
    campaigns: Tree<(u64, u64)>,
}

#[derive(Default)]
struct TierDelta {
    recent: BTreeMap<Reverse<(u64, u64)>, bool>,
    walk: BTreeMap<u64, bool>,
    campaigns: BTreeMap<(u64, u64), bool>,
}

// Net index mutations are unique by key. Unchanged memberships cancel;
// keys of different books cannot alias because the ID is part of each key.
fn stage<T: Ord>(ops: &mut BTreeMap<T, bool>, key: T, insert: bool) {
    use std::collections::btree_map::Entry as MapEntry;
    match ops.entry(key) {
        MapEntry::Vacant(slot) => { slot.insert(insert); }
        MapEntry::Occupied(slot) => {
            assert_ne!(*slot.get(), insert);
            slot.remove();
        }
    }
}

impl TierDelta {
    fn stage_book(&mut self, book: Book, insert: bool) {
        if book.campaign == 0 {
            stage(&mut self.recent, Reverse((book.created, book.id)), insert);
            stage(&mut self.walk, book.id, insert);
        } else {
            stage(&mut self.campaigns, (book.campaign, book.id), insert);
        }
    }
}

fn apply_map<T: Copy + Ord>(tree: &Tree<T>, ops: BTreeMap<T, bool>, c: &mut Copies) -> Tree<T> {
    tree.apply_sorted(&ops.into_iter().collect::<Vec<_>>(), c)
}

trait SourceEntry: Copy + Ord {
    fn from_book(book: Book) -> Self;
    fn book(self) -> Book;

    fn key(id: u64) -> Self {
        Self::from_book(entry_key(id).0)
    }
}

impl SourceEntry for Entry {
    fn from_book(book: Book) -> Self {
        Self(book)
    }

    fn book(self) -> Book {
        self.0
    }
}

#[derive(Clone)]
struct WholeIndex<E: SourceEntry = Entry> {
    source: Tree<E>,
    public: Tree<u64>,
    tiers: [TreeTier; 3],
}

impl<E: SourceEntry> WholeIndex<E> {
    fn build(books: &[Book]) -> Self {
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
            TreeTier {
                recent: Tree::build(recent),
                walk: Tree::build(walk),
                campaigns: Tree::build(campaigns),
            }
        });
        Self {
            source: Tree::build(books.iter().copied().map(E::from_book).collect()),
            public: Tree::build(books.iter().filter(|b| b.public).map(|b| b.id).collect()),
            tiers,
        }
    }

    fn updated(&self, changes: &[(u64, Option<Book>)]) -> (Self, Copies) {
        self.updated_mode(changes, false)
    }

    fn updated_mode(&self, changes: &[(u64, Option<Book>)], fused: bool) -> (Self, Copies) {
        assert!(changes.len() <= 1024);
        assert!(changes.windows(2).all(|p| p[0].0 < p[1].0));
        let mut c = Copies::default();
        let mut removals = Vec::new();
        let mut insertions = Vec::new();
        let mut source_ops = Vec::new();
        let mut public = BTreeMap::new();
        let mut deltas: [TierDelta; 3] = std::array::from_fn(|_| TierDelta::default());
        for &(id, new) in changes {
            assert!(id > 0);
            let old = self.source.get(E::key(id)).map(|entry| entry.book());
            if let Some(b) = new {
                assert_eq!(b.id, id);
            }
            if fused {
                if old.map(fields) == new.map(fields) {
                    continue;
                }
                source_ops.push((E::key(id), old.is_some(), new.map(E::from_book)));
            }
            if let Some(b) = old {
                if !fused { removals.push((E::from_book(b), false)); }
                if b.public { stage(&mut public, id, false); }
                if let Some(level) = min_tier(b) { deltas[level].stage_book(b, false); }
            }
            if let Some(b) = new {
                assert_eq!(b.id, id);
                if !fused { insertions.push((E::from_book(b), true)); }
                if b.public { stage(&mut public, id, true); }
                if let Some(level) = min_tier(b) { deltas[level].stage_book(b, true); }
            }
        }

        // Entry orders only by stable ID. A changed payload cannot be
        // cancelled as an unchanged key. Use two validated grouped passes;
        // a single-pass payload rewrite is a separate optimization.
        let source = if fused {
            self.source.apply_source_sorted(&source_ops, &mut c)
        } else {
            self.source.apply_sorted(&removals, &mut c)
                .apply_sorted(&insertions, &mut c)
        };
        let public = apply_map(&self.public, public, &mut c);
        let mut deltas = deltas.into_iter();
        let tiers = std::array::from_fn(|level| {
            let delta = deltas.next().unwrap();
            let old = &self.tiers[level];
            TreeTier {
                recent: apply_map(&old.recent, delta.recent, &mut c),
                walk: apply_map(&old.walk, delta.walk, &mut c),
                campaigns: apply_map(&old.campaigns, delta.campaigns, &mut c),
            }
        });
        (Self { source, public, tiers }, c)
    }

    fn logical_bytes(&self) -> usize {
        self.source.logical_bytes() + self.public.logical_bytes()
            + self.tiers.iter().map(|t| {
                t.recent.logical_bytes() + t.walk.logical_bytes() + t.campaigns.logical_bytes()
            }).sum::<usize>()
    }

    fn bytes(&self, seen: &mut HashSet<usize>) -> usize {
        self.source.bytes(seen) + self.public.bytes(seen)
            + self.tiers.iter().map(|t| {
                t.recent.bytes(seen) + t.walk.bytes(seen) + t.campaigns.bytes(seen)
            }).sum::<usize>()
    }

    fn select(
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
            if let Some(b) = self.source.get(E::key(id)).map(|entry| entry.book())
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
        if self.public.len() > 0 && walk.len() > 0 {
            let lo = self.public.at(0);
            let hi = self.public.at(self.public.len() - 1);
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

fn flat_unique(index: &TieredIndex, seen: &mut HashSet<usize>) -> usize {
    flat_bytes(&index.source, seen) + flat_bytes(&index.public, seen)
        + index.tiers.iter().map(|t| {
            flat_bytes(&t.recent, seen) + flat_bytes(&t.walk, seen)
                + flat_bytes(&t.campaigns, seen)
        }).sum::<usize>()
}

fn fields(b: Book) -> (u64, u64, u64, u8, u8, bool, bool) {
    (b.id, b.created, b.campaign, b.tier, b.audience, b.public, b.pending_deletion)
}

fn check_source<E: SourceEntry>(books: &[Book], flat: &TieredIndex, tree: &WholeIndex<E>) {
    assert_eq!(tree.source.len(), books.len());
    assert_eq!(flat.source.len, books.len());
    tree.source.check(&books.iter().copied().map(E::from_book).collect::<Vec<_>>());
    // Entry equality ignores payload, so compare every field independently.
    for (i, &b) in books.iter().enumerate() {
        assert_eq!(fields(flat.source.at(i).0), fields(b));
        assert_eq!(fields(tree.source.at(i).book()), fields(b));
    }
}

fn check_membership<E: SourceEntry>(books: &[Book], flat: &TieredIndex, tree: &WholeIndex<E>) {
    flat.check();
    check_source(books, flat, tree);
    let public: Vec<_> = books.iter().filter(|b| b.public).map(|b| b.id).collect();
    tree.public.check(&public);
    assert!(flat.public.leaves.iter().flat_map(|v| v.iter()).copied().eq(public.iter().copied()));
    for level in 0..3 {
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
        recent.sort_unstable();
        campaigns.sort_unstable();
        let t = &tree.tiers[level];
        let f = &flat.tiers[level];
        t.recent.check(&recent);
        t.walk.check(&walk);
        t.campaigns.check(&campaigns);
        assert!(f.recent.leaves.iter().flat_map(|v| v.iter()).copied().eq(recent.iter().copied()));
        assert!(f.walk.leaves.iter().flat_map(|v| v.iter()).copied().eq(walk.iter().copied()));
        assert!(f.campaigns.leaves.iter().flat_map(|v| v.iter()).copied().eq(campaigns.iter().copied()));
    }
}

fn hide_cases(books: &[Book]) -> Vec<Vec<u64>> {
    let mut hides = vec![
        vec![], vec![1, 17, 34, 51, 1_000_000_000],
        books.iter().filter(|b| b.campaign != 0).take(64).map(|b| b.id).collect(),
        books.iter().filter(|b| b.campaign != 0).take(65).map(|b| b.id).collect(),
        books.iter().rev().take(4096).map(|b| b.id).collect(),
    ];
    for h in &mut hides { h.sort_unstable(); h.dedup(); }
    hides
}

fn parity<E: SourceEntry>(books: &[Book], ranked: &RankedIndex, flat: &TieredIndex, tree: &WholeIndex<E>) -> usize {
    check_membership(books, flat, tree);
    let hides = hide_cases(books);
    let mut cases = 0;
    for level in 0..3 {
        for bucket in [0, 1, 7, 1000, u64::MAX] {
            for hidden in &hides {
                let expected = baseline(books, ranked, level, bucket, hidden, true, false);
                assert_eq!(flat.select(level, bucket, hidden, true, false), expected);
                assert_eq!(tree.select(level, bucket, hidden, true, false), expected,
                    "level={level} bucket={bucket} hidden={}", hidden.len());
                cases += 1;
            }
        }
    }
    for (valid, all_hidden) in [(false, false), (true, true)] {
        let expected = baseline(books, ranked, 2, 7, &[], valid, all_hidden);
        assert_eq!(flat.select(2, 7, &[], valid, all_hidden), expected);
        assert_eq!(tree.select(2, 7, &[], valid, all_hidden), expected);
        cases += 1;
    }
    cases
}

fn reads(label: &str, n: usize, books: &[Book], ranked: &RankedIndex, flat: &TieredIndex, tree: &WholeIndex) {
    let hides = hide_cases(books);
    for level in 0..3 {
        for h in [0, 2, 3, 4] {
            let hidden = &hides[h];
            let mut times = [Vec::new(), Vec::new(), Vec::new()];
            for repeat in 0..5 {
                for arm in 0..3 {
                    let variant = (arm + repeat) % 3;
                    let start = Instant::now();
                    for i in 0..32_u64 {
                        let bucket = i.wrapping_mul(7919).wrapping_add(17);
                        let result = match variant {
                            0 => baseline(books, ranked, level, bucket, hidden, true, false),
                            1 => flat.select(level, bucket, hidden, true, false),
                            _ => tree.select(level, bucket, hidden, true, false),
                        };
                        black_box(result);
                    }
                    times[variant].push(start.elapsed().as_nanos() / 32);
                }
            }
            let [dense_ns, flat_ns, tree_ns] = times.map(|mut times| median(&mut times));
            println!("HOME_MATRAS_WHOLE_READ books={n} fixture={label} level={level} hide={} dense_ns={dense_ns} flat_ns={flat_ns} tree_ns={tree_ns}", hidden.len());
        }
    }
}

fn run(label: &str, mut books: Vec<Book>) -> usize {
    let n = books.len();
    let mut ranked = RankedIndex::build(&books);
    let mut flat = TieredIndex::build(&books);
    let mut tree = WholeIndex::<Entry>::build(&books);
    let mut cases = parity(&books, &ranked, &flat, &tree);
    println!("HOME_MATRAS_WHOLE_BUILD books={n} fixture={label} dense_bytes={} flat_bytes={} tree_bytes={}",
        ranked.bytes() + books.capacity() * std::mem::size_of::<Book>(), flat.bytes(), tree.bytes(&mut HashSet::new()));
    reads(label, n, &books, &ranked, &flat, &tree);

    let sizes = [1, 1, 64, 512, 1024, 1, 1];
    let mut max_tree_bytes = tree.bytes(&mut HashSet::new());
    let mut max_pair_bytes = max_tree_bytes;
    for step in 0..sizes.len()+3 {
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
        } else {
            vec![(1, None)] // missing deletion is a no-op
        };
        let old_expected = baseline(&books, &ranked, 2, 7, &[], true, false);
        let mut times = [Vec::new(), Vec::new()];
        let mut next_flat = None;
        let mut next_tree = None;
        for repeat in 0..5 {
            for arm in 0..2 {
                let start = Instant::now();
                if (arm + repeat) % 2 == 0 {
                    let result = flat.updated(&edits);
                    times[0].push(start.elapsed().as_nanos());
                    if repeat == 4 { next_flat = Some(result); } else { black_box(&result); }
                } else {
                    let result = tree.updated(&edits);
                    times[1].push(start.elapsed().as_nanos());
                    if repeat == 4 { next_tree = Some(result); } else { black_box(&result); }
                }
            }
        }
        let (f, fw) = next_flat.unwrap();
        let (t, tw) = next_tree.unwrap();
        // Validate old source and membership again while candidate is retained.
        check_membership(&books, &flat, &tree);
        assert_eq!(tree.select(2, 7, &[], true, false), old_expected);
        assert_eq!(flat.select(2, 7, &[], true, false), old_expected);
        apply(&mut books, &edits);
        let start = Instant::now();
        ranked = RankedIndex::build(&books);
        let dense_ns = start.elapsed().as_nanos();
        cases += parity(&books, &ranked, &f, &t);
        let mut fs = HashSet::new();
        let fp = flat_unique(&flat, &mut fs) + flat_unique(&f, &mut fs);
        let mut ts = HashSet::new();
        let tp = tree.bytes(&mut ts) + t.bytes(&mut ts);
        let tb = t.bytes(&mut HashSet::new());
        max_tree_bytes = max_tree_bytes.max(tb);
        max_pair_bytes = max_pair_bytes.max(tp);
        let [flat_ns, tree_ns] = times.map(|mut times| median(&mut times));
        println!("HOME_MATRAS_WHOLE_UPDATE books={n} fixture={label} step={step} keys={} dense_ns={dense_ns} flat_ns={flat_ns} tree_ns={tree_ns} flat_entries={} flat_directory={} tree_entries={} tree_nodes={} flat_bytes={} tree_bytes={tb} flat_pair_bytes={fp} tree_pair_bytes={tp}",
            edits.len(), fw.touched, fw.directory, tw.entries, tw.nodes, f.bytes());
        flat = f;
        tree = t;
    }
    reads(label, n, &books, &ranked, &flat, &tree);
    println!("HOME_MATRAS_WHOLE_PARITY_OK books={n} fixture={label} cases={cases} max_tree_bytes={max_tree_bytes} max_pair_bytes={max_pair_bytes} budget_ok={}", max_tree_bytes <= 64 * 1024 * 1024);
    cases
}

#[test]
#[ignore = "only exact diagnostic branch"]
fn whole_disjoint_directory_parity_and_cost() {
    assert_eq!(std::env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
    assert_eq!(std::env::var("GITHUB_EVENT_NAME").as_deref(), Ok("pull_request"));
    assert_eq!(std::env::var("GITHUB_REPOSITORY").as_deref(), Ok("calex794/tor"));
    assert_eq!(std::env::var("GITHUB_HEAD_REF").as_deref(), Ok("i/tor-home-matras-whole-01"));
    let n: usize = std::env::var("HOME_INDEX_BOOKS").unwrap().parse().unwrap();
    assert!([100_000, 1_000_000].contains(&n));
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
        let t = WholeIndex::<Entry>::build(&sample);
        cases += parity(&sample, &r, &f, &t);
    }
    assert_eq!(cases, 1925);
    println!("HOME_MATRAS_WHOLE_ALL_OK books={n} cases={cases}");
}

#[cfg(test)]
mod packed;

#[cfg(test)]
mod upsert;

#[cfg(test)]
mod journal;
