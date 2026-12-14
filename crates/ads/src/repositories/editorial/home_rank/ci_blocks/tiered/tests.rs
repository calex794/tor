//! Differential parity and measurements on the same fixtures and runner.
use super::*;
use super::super::tests::{apply, baseline, book, changes};
use super::super::super::ranked::RankedIndex;
use std::hint::black_box;
use std::time::Instant;

fn guard() -> usize {
    assert_eq!(std::env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
    assert_eq!(std::env::var("GITHUB_EVENT_NAME").as_deref(), Ok("pull_request"));
    assert_eq!(std::env::var("GITHUB_REPOSITORY").as_deref(), Ok("calex794/tor"));
    assert_eq!(std::env::var("GITHUB_HEAD_REF").as_deref(), Ok("i/tor-home-index-compact-journal-01"));
    let n = std::env::var("HOME_LOAD_BOOKS").unwrap().parse().unwrap();
    assert!([100_000, 1_000_000].contains(&n));
    n
}

fn hidden_cases(books: &[Book]) -> Vec<Vec<u64>> {
    let mut hides = vec![
        vec![], vec![1, 17, 34, 51, 1_000_000_000],
        books.iter().filter(|b| b.campaign != 0).take(64).map(|b| b.id).collect(),
        books.iter().filter(|b| b.campaign != 0).take(65).map(|b| b.id).collect(),
        books.iter().rev().take(4096).map(|b| b.id).collect(),
    ];
    for h in &mut hides {
        h.sort_unstable();
        h.dedup();
    }
    hides
}

fn fields(b: Book) -> (u64, u64, u64, u8, u8, bool, bool) {
    (b.id, b.created, b.campaign, b.tier, b.audience, b.public, b.pending_deletion)
}

fn parity(books: &[Book], ranked: &RankedIndex, cumulative: &BlockIndex,
          tiered: &TieredIndex) -> usize {
    tiered.check();
    cumulative.check();
    assert_eq!(books.len(), tiered.source.len);
    for (i, &b) in books.iter().enumerate() {
        assert_eq!(fields(b), fields(tiered.source.at(i).0));
    }
    let mut cases = 0;
    for level in 0..3 {
        for bucket in [0, 1, 7, 1000, u64::MAX] {
            for hidden in hidden_cases(books) {
                let expected = baseline(books, ranked, level, bucket, &hidden, true, false);
                assert_eq!(cumulative.select(level, bucket, &hidden, true, false), expected);
                assert_eq!(tiered.select(level, bucket, &hidden, true, false), expected,
                           "level={level} bucket={bucket} hidden={}", hidden.len());
                cases += 1;
            }
        }
    }
    for (valid, all_hidden) in [(false, false), (true, true)] {
        let expected = baseline(books, ranked, 2, 7, &[], valid, all_hidden);
        assert_eq!(tiered.select(2, 7, &[], valid, all_hidden), expected);
        cases += 1;
    }
    cases
}

fn med(values: &mut [u128]) -> u128 {
    values.sort_unstable();
    values[values.len() / 2]
}

// 5 paired repetitions, rotating arm order, 32 deterministic bucket values.
// Prepare Hide arrays outside timing. Baseline includes ordinal resolution;
// the two block candidates use the same stable IDs. No database or allocation
// telemetry inside the measured interval. End-to-end serving remains separate.
fn reads(n: usize, books: &[Book], ranked: &RankedIndex,
         cumulative: &BlockIndex, tiered: &TieredIndex) {
    let hides = hidden_cases(books);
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
                            1 => cumulative.select(level, bucket, hidden, true, false),
                            _ => tiered.select(level, bucket, hidden, true, false),
                        };
                        black_box(result);
                    }
                    times[variant].push(start.elapsed().as_nanos() / 32);
                }
            }
            println!("HOME_TIER_READ books={n} level={level} hide={} ranked_ns={} cumulative_ns={} tiered_ns={}",
                     hidden.len(), med(&mut times[0]), med(&mut times[1]), med(&mut times[2]));
        }
    }
}

#[test]
#[ignore = "only exact diagnostic branch"]
fn disjoint_keys_preserve_exact_rank_and_selection() {
    let n = guard();
    // Independently check the union rank and cursor on interleaved uneven sets.
    let a = Blocks::build((0..1000_u64).filter(|i| i % 3 == 0).collect());
    let b = Blocks::build((0..1000_u64).filter(|i| i % 3 == 1).collect());
    let c = Blocks::build((0..1000_u64).filter(|i| i % 3 == 2).collect());
    let u = Union::new([&a, &b, &c], 2);
    for i in 0..1000 {
        assert_eq!(u.at(i), i as u64);
        assert_eq!(u.rank(i as u64), i);
        assert_eq!(u.iter(Some(i as u64)).next(), Some(i as u64));
    }
    assert_eq!(u.iter(None).collect::<Vec<_>>(), (0..1000).collect::<Vec<_>>());

    // Use a stride coprime to 3: the previous stride 3 accidentally
    // initialized every Book at tier 0 (later edits did change tiers).
    let mut books: Vec<_> = (1..=n as u64).map(|i| book(i * 4)).collect();
    let mut distribution = [0_usize; 3];
    for b in &books {
        distribution[usize::from(b.tier)] += 1;
    }
    assert!(distribution.iter().all(|&count| count >= n / 3));
    println!("HOME_TIER_FIXTURE books={n} tier_counts={distribution:?}");
    let mut ranked = RankedIndex::build(&books);
    let start = Instant::now();
    let mut cumulative = BlockIndex::build(&books);
    let cumulative_us = start.elapsed().as_micros();
    let start = Instant::now();
    let mut tiered = TieredIndex::build(&books);
    let tiered_us = start.elapsed().as_micros();
    let initial_bytes = tiered.bytes();
    println!("HOME_TIER_BUILD books={n} ranked_bytes={} cumulative_bytes={} tiered_bytes={} cumulative_us={cumulative_us} tiered_us={tiered_us}",
        ranked.bytes() + books.capacity() * size_of::<Book>(), cumulative.bytes(), initial_bytes);
    let mut cases = parity(&books, &ranked, &cumulative, &tiered);
    reads(n, &books, &ranked, &cumulative, &tiered);
    let mut max_single = 0;
    for (step, size) in [1, 1, 1, 64, 512, 1024, 1, 1, 1].into_iter().enumerate() {
        let edits = changes(&books, size, step + 1);
        let old_expected = tiered.select(2, 7, &[], true, false);
        let (next_a, work_a, a_us, next_b, work_b, b_us);
        // Counterbalance which generation is built first.
        if step % 2 == 0 {
            let start = Instant::now();
            (next_a, work_a) = cumulative.updated(&edits);
            a_us = start.elapsed().as_micros();
            let start = Instant::now();
            (next_b, work_b) = tiered.updated(&edits);
            b_us = start.elapsed().as_micros();
        } else {
            let start = Instant::now();
            (next_b, work_b) = tiered.updated(&edits);
            b_us = start.elapsed().as_micros();
            let start = Instant::now();
            (next_a, work_a) = cumulative.updated(&edits);
            a_us = start.elapsed().as_micros();
        }
        apply(&mut books, &edits);
        ranked = RankedIndex::build(&books);
        assert_eq!(tiered.select(2, 7, &[], true, false), old_expected);
        cases += parity(&books, &ranked, &next_a, &next_b);
        if size == 1 {
            max_single = max_single.max(work_b.touched);
        }
        println!("HOME_TIER_UPDATE books={n} keys={size} step={step} cumulative_us={a_us} tiered_us={b_us} cumulative_touched={} tiered_touched={} cumulative_directory={} tiered_directory={} cumulative_bytes={} tiered_bytes={}",
                 work_a.touched, work_b.touched, work_a.directory, work_b.directory,
                 next_a.bytes(), next_b.bytes());
        cumulative = next_a;
        tiered = next_b;
    }
    let mut first = book(1);
    first.public = true;
    first.campaign = 0;
    let mut last = book(n as u64 * 4 + 100_000);
    last.public = true;
    last.campaign = 0;
    for edits in [vec![(first.id, Some(first)), (last.id, Some(last))],
                  vec![(first.id, None), (last.id, None)]] {
        cumulative = cumulative.updated(&edits).0;
        tiered = tiered.updated(&edits).0;
        apply(&mut books, &edits);
        ranked = RankedIndex::build(&books);
        cases += parity(&books, &ranked, &cumulative, &tiered);
    }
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
        let a = BlockIndex::build(&sample);
        let b = TieredIndex::build(&sample);
        cases += parity(&sample, &r, &a, &b);
    }
    println!("HOME_TIER_PARITY_OK books={n} cases={cases} max_single_touched={max_single} final_cumulative_bytes={} final_tiered_bytes={}",
             cumulative.bytes(), tiered.bytes());
    assert!(max_single <= 16384);
    // Screening gate only: retain complete evidence before checking the
    // single-generation memory estimate. Do not equate this with RSS.
    assert!(tiered.bytes() * 100 <= cumulative.bytes() * 85);
}
