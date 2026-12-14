//! Diagnostic only: one index implementation in each fresh Linux process.
//! No allocator replacement, unsafe code, or full oracle in the measured process.
use super::packed::PackedEntry;
use super::*;
use sha2::{Digest, Sha256};
use std::fs;

enum State {
    Dense(Vec<Book>, RankedIndex),
    Flat(TieredIndex),
    Normal(WholeIndex<Entry>),
    Packed(WholeIndex<PackedEntry>, bool),
}

impl State {
    fn build(arm: &str, books: Vec<Book>) -> Self {
        match arm {
            "dense" => {
                let ranked = RankedIndex::build(&books);
                Self::Dense(books, ranked)
            }
            "flat" => Self::Flat(TieredIndex::build(&books)),
            "normal" => Self::Normal(WholeIndex::<Entry>::build(&books)),
            "packed" => Self::Packed(WholeIndex::<PackedEntry>::build(&books), false),
            "fused" => Self::Packed(WholeIndex::<PackedEntry>::build(&books), true),
            _ => panic!("unknown arm"),
        }
    }

    fn get(&self, id: u64) -> Option<Book> {
        match self {
            Self::Dense(books, _) => books.binary_search_by_key(&id, |b| b.id).ok().map(|i| books[i]),
            Self::Flat(index) => index.source.get(entry_key(id)).map(|e| e.0),
            Self::Normal(index) => index.source.get(Entry::key(id)).map(|e| e.book()),
            Self::Packed(index, _) => index.source.get(PackedEntry::key(id)).map(|e| e.book()),
        }
    }

    fn updated(&self, edits: &[(u64, Option<Book>)]) -> Self {
        match self {
            Self::Dense(books, _) => {
                let mut next = books.clone();
                apply(&mut next, edits);
                let ranked = RankedIndex::build(&next);
                Self::Dense(next, ranked)
            }
            Self::Flat(index) => Self::Flat(index.updated(edits).0),
            Self::Normal(index) => Self::Normal(index.updated(edits).0),
            Self::Packed(index, fused) => Self::Packed(index.updated_mode(edits, *fused).0, *fused),
        }
    }

    fn digest(&self, n: usize) -> String {
        let hides = [
            Vec::new(),
            (1..=64).map(|i| i * 4).collect::<Vec<_>>(),
            (1..=4096).map(|i| (n as u64 - 4096 + i) * 4).collect(),
        ];
        let mut hash = Sha256::new();
        for level in 0..3 {
            for bucket in [0, 1, 7, 1000, u64::MAX] {
                for hidden in &hides {
                    let (editorial, organic) = match self {
                        Self::Dense(books, ranked) =>
                            baseline(books, ranked, level, bucket, hidden, true, false),
                        Self::Flat(index) => index.select(level, bucket, hidden, true, false),
                        Self::Normal(index) => index.select(level, bucket, hidden, true, false),
                        Self::Packed(index, _) => index.select(level, bucket, hidden, true, false),
                    };
                    for ids in [editorial, organic] {
                        hash.update((ids.len() as u64).to_le_bytes());
                        for id in ids {
                            hash.update(id.to_le_bytes());
                        }
                    }
                }
            }
        }
        format!("{:x}", hash.finalize())
    }
}

fn kib(contents: &str, key: &str) -> Option<u64> {
    contents.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        if name != key { return None; }
        let mut words = value.split_whitespace();
        let n = words.next()?.parse().ok()?;
        assert_eq!(words.next(), Some("kB"));
        Some(n)
    })
}

// Linux clear_refs=5 resets this process's RSS high-water mark, if allowed.
// Capture every peak before the next reset; do not call the final VmHWM a
// lifetime maximum. If reset is denied, the reported peak is cumulative.
fn begin() -> bool {
    fs::write("/proc/self/clear_refs", b"5\n").is_ok()
}

fn sample(step: usize, stage: &str, reset: bool, elapsed_ns: u128) {
    // Read status before opening smaps_rollup; measurement overhead stays
    // outside the measured operation and is small but not zero.
    let status = fs::read_to_string("/proc/self/status").unwrap();
    let rollup = fs::read_to_string("/proc/self/smaps_rollup").unwrap_or_default();
    let optional = |text: &str, key: &str| {
        kib(text, key).map_or_else(|| "na".to_owned(), |v| v.to_string())
    };
    println!(
        "HOME_MATRAS_RSS step={step} stage={stage} reset={} elapsed_ns={elapsed_ns} rss_kib={} hwm_kib={} anon_kib={} rollup_rss_kib={} pss_kib={} private_dirty_kib={}",
        u8::from(reset), kib(&status, "VmRSS").unwrap(), kib(&status, "VmHWM").unwrap(),
        optional(&status, "RssAnon"), optional(&rollup, "Rss"),
        optional(&rollup, "Pss"), optional(&rollup, "Private_Dirty")
    );
}

fn batch(state: &State, n: usize, step: usize, count: usize) -> Vec<(u64, Option<Book>)> {
    let mut edits = Vec::with_capacity(count);
    for i in 0..count {
        let id = (((i * n / count + step * 379) % n) as u64 + 1) * 4;
        let old = state.get(id);
        let mut b = old.unwrap_or_else(|| book(id));
        let next = match i % 7 {
            0 => { b.created = b.created.wrapping_add(100001 + step as u64); Some(b) }
            1 => { b.public = !b.public; Some(b) }
            2 => { b.tier = (b.tier + 1) % 3; Some(b) }
            3 => { b.campaign = if b.campaign == 0 { id + 10_000_000 } else { 0 }; Some(b) }
            4 => { b.audience = (b.audience + 1) % 3; Some(b) }
            5 => { b.pending_deletion = !b.pending_deletion; Some(b) }
            _ => None,
        };
        edits.push((id, next));
    }
    edits.sort_unstable_by_key(|e| e.0);
    assert!(edits.windows(2).all(|p| p[0].0 < p[1].0));
    edits
}

#[test]
#[ignore = "only exact diagnostic branch, separate fresh processes"]
fn isolated_generation_rss() {
    assert_eq!(std::env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
    assert_eq!(std::env::var("GITHUB_EVENT_NAME").as_deref(), Ok("pull_request"));
    assert_eq!(std::env::var("GITHUB_REPOSITORY").as_deref(), Ok("calex794/tor"));
    assert_eq!(std::env::var("GITHUB_HEAD_REF").as_deref(), Ok("i/tor-home-matras-rss-01"));
    let n: usize = std::env::var("HOME_INDEX_BOOKS").unwrap().parse().unwrap();
    assert!([100_000, 1_000_000].contains(&n));
    let arm = std::env::var("HOME_INDEX_ARM").unwrap();
    let fixture = std::env::var("HOME_INDEX_FIXTURE").unwrap();
    let repeat = std::env::var("HOME_INDEX_REPEAT").unwrap();
    assert!(["dense", "flat", "normal", "packed", "fused"].contains(&arm.as_str()));
    assert!(["balanced", "all_basic_organic"].contains(&fixture.as_str()));
    println!("HOME_MATRAS_RSS_START books={n} arm={arm} fixture={fixture} repeat={repeat}");

    sample(0, "baseline", false, 0);
    let reset = begin();
    let start = Instant::now();
    let mut books: Vec<_> = (1..=n as u64).map(|i| book(i * 4)).collect();
    if fixture == "all_basic_organic" {
        for b in &mut books {
            b.tier = 0;
            b.audience = 0;
            b.campaign = 0;
            b.public = true;
            b.pending_deletion = false;
        }
    }
    sample(0, "input", reset, start.elapsed().as_nanos());
    let reset = begin();
    let start = Instant::now();
    // Dense owns the input; all other builds release it when they return.
    let mut current = State::build(&arm, books);
    sample(0, "built", reset, start.elapsed().as_nanos());
    let reset = begin();
    let start = Instant::now();
    let mut previous_digest = current.digest(n);
    sample(0, "warm", reset, start.elapsed().as_nanos());
    println!("HOME_MATRAS_RSS_DIGEST step=0 value={previous_digest}");

    for (i, count) in [1, 64, 512, 1024, 1024, 1024, 1024, 1024, 1024, 1024, 1024, 1024]
        .into_iter().enumerate()
    {
        let step = i + 1;
        let edits = batch(&current, n, step, count);
        let old_fields: Vec<_> = edits.iter().map(|&(id, _)| current.get(id).map(fields)).collect();
        sample(step, "before", false, 0);
        let reset = begin();
        let start = Instant::now();
        let next = current.updated(&edits);
        let elapsed = start.elapsed().as_nanos();
        sample(step, "held", reset, elapsed);

        // These bounded checks are deliberately outside the update peak.
        // Compare SHA-256 of exact ordered selection IDs across processes
        // in the driver; full source parity is exercised by earlier tests.
        for (i, &(id, expected)) in edits.iter().enumerate() {
            assert_eq!(current.get(id).map(fields), old_fields[i]);
            assert_eq!(next.get(id).map(fields), expected.map(fields));
        }
        assert_eq!(current.digest(n), previous_digest);
        previous_digest = next.digest(n);
        println!("HOME_MATRAS_RSS_DIGEST step={step} value={previous_digest}");
        sample(step, "verified", false, 0);

        let reset = begin();
        let start = Instant::now();
        let old = std::mem::replace(&mut current, next);
        drop(old);
        sample(step, "released", reset, start.elapsed().as_nanos());
    }

    let reset = begin();
    let start = Instant::now();
    drop(current);
    sample(13, "dropped", reset, start.elapsed().as_nanos());
    println!("HOME_MATRAS_RSS_OK books={n} arm={arm} fixture={fixture} repeat={repeat}");
}
