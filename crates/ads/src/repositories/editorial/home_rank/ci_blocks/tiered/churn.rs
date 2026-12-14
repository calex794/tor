//! Evidence only: sustained immutable-generation churn, not HTTP/RSS acceptance.
use super::*;
use super::super::tests::baseline;
use super::super::super::ranked::RankedIndex;
use std::time::Instant;

const BUDGET: usize = 64 * 1024 * 1024;
const STEPS: usize = 96;

fn fixture(n: usize, profile: usize) -> Vec<Book> {
    (1..=n as u64).map(|i| {
        let id = i * 4;
        Book {
            id,
            created: id.wrapping_mul(7919) % 1_000_003,
            campaign: if profile == 1 && i % 17 == 0 { id + 10_000_000 } else { 0 },
            tier: if profile == 1 { (i % 3) as u8 } else { 0 },
            audience: 0,
            public: profile != 2 || i % 4093 == 0,
            pending_deletion: false,
        }
    }).collect()
}

fn compare(reference: &[Book], index: &TieredIndex) -> usize {
    index.check();
    assert_eq!(reference.len(), index.source.len);
    for (i, &book) in reference.iter().enumerate() {
        assert!(same_book(book, index.source.at(i).0));
    }
    let dense = RankedIndex::build(reference);
    let mut hides = reference.iter().rev().take(4096).map(|b| b.id).collect::<Vec<_>>();
    hides.sort_unstable();
    let mut count = 0;
    for level in 0..3 {
        for bucket in [0, 7, 1000, u64::MAX] {
            for hidden in [&[][..], &hides[..64], &hides[..65], &hides[..]] {
                assert_eq!(index.select(level,bucket,hidden,true,false),
                    baseline(reference,&dense,level,bucket,hidden,true,false));
                count += 1;
            }
        }
    }
    count
}

#[test]
#[ignore = "only exact diagnostic branch"]
fn compact_generation_budget_under_repeated_changes() {
    assert_eq!(std::env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
    assert_eq!(std::env::var("GITHUB_EVENT_NAME").as_deref(), Ok("pull_request"));
    assert_eq!(std::env::var("GITHUB_REPOSITORY").as_deref(), Ok("calex794/tor"));
    assert_eq!(std::env::var("GITHUB_HEAD_REF").as_deref(), Ok("i/tor-home-index-compact-journal-01"));
    let scale: usize = std::env::var("HOME_LOAD_BOOKS").unwrap().parse().unwrap();
    assert!([100_000,1_000_000].contains(&scale));
    // At the large scale also hit the actual installed source-row cap.
    let n = if scale == 1_000_000 { 1_001_000 } else { scale };
    let mut violations = 0;
    for (profile, name) in ["all_basic_dense", "mixed", "sparse_public"].into_iter().enumerate() {
        let mut reference = fixture(n,profile);
        let mut index = TieredIndex::build(&reference);
        let initial = index.bytes();
        let mut peak = initial;
        let mut cases = compare(&reference,&index);
        let mut timings = Vec::new();
        let mut changed = 0;
        let mut touched_peak = 0;
        for step in 0..STEPS {
            let count = [1,64,512,1024][step % 4];
            let mut edits = Vec::with_capacity(count);
            // Evenly distributed non-duplicate keys, offset per generation.
            // Date movement exercises cross-leaf splits; tier and campaign
            // changes exercise disjoint membership and local merges.
            for k in 0..count {
                let pos = (k*n/count + step*7919) % n;
                let mut b = reference[pos];
                match (k+step)%7 {
                    0 => b.created = b.created.saturating_add(1_000_007 + step as u64),
                    1 => b.tier = (b.tier+1)%3,
                    2 => b.campaign = if b.campaign==0 { b.id+10_000_000 } else { 0 },
                    3 => b.public = !b.public,
                    4 => b.pending_deletion = !b.pending_deletion,
                    5 => b.audience = (b.audience+1)%3,
                    _ => b.created = b.created.saturating_sub(100),
                }
                edits.push((b.id,Some(b)));
                reference[pos] = b;
            }
            edits.sort_unstable_by_key(|e| e.0);
            assert!(edits.windows(2).all(|p|p[0].0<p[1].0));
            let old_bounds = index.public.extremes;
            let old_selected = index.select(2,7,&[],true,false);
            let retained = index.clone();
            let start = Instant::now();
            let (next, work) = index.updated(&edits);
            timings.push(start.elapsed().as_micros());
            assert_eq!(retained.public.extremes,old_bounds);
            assert_eq!(retained.select(2,7,&[],true,false),old_selected);
            assert_eq!(index.source.len,next.source.len);
            touched_peak = touched_peak.max(work.touched);
            let bytes = next.bytes();
            peak = peak.max(bytes);
            if bytes > BUDGET { violations += 1; }
            changed += count;
            index = next;
            if (step+1)%16==0 {
                cases+=compare(&reference,&index);
                println!("HOME_COMPACT_CHURN books={n} profile={name} step={} changed={changed} bytes={bytes} peak_bytes={peak} update_us={} touched={}",
                    step+1,timings.last().unwrap(),work.touched);
            }
        }
        timings.sort_unstable();
        let p95 = timings[(timings.len()*95).div_ceil(100)-1];
        println!("HOME_COMPACT_PROFILE_OK books={n} profile={name} generations={STEPS} changed={changed} cases={cases} initial_bytes={initial} peak_bytes={peak} final_bytes={} update_p95_us={p95} max_touched={touched_peak} budget_ok={}",
            index.bytes(),peak<=BUDGET);
        if initial > BUDGET { violations+=1; }
    }
    println!("HOME_COMPACT_CHURN_DONE books={n} profiles=3 generations={} violations={violations}",3*STEPS);
    assert_eq!(violations,0,"generation budget exceeded");
}
