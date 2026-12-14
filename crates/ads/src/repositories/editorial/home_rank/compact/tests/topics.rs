//! Evidence only. Exact bounded theme prefixes over the existing compact selector.
use super::{preferred_reference, *};
use std::collections::{BTreeMap, BinaryHeap};
use std::hint::black_box;
use std::time::Instant;

const TOPICS: usize = 12;

#[derive(Clone)]
enum Posting<K: Copy + Ord> {
    Flat(Vec<K>),
    Blocked(Blocks<K>),
}

impl<K: Copy + Ord> Posting<K> {
    fn new(mut values: Vec<K>, blocked: bool) -> Self {
        values.sort_unstable();
        values.dedup();
        if blocked {
            Self::Blocked(Blocks::build(values))
        } else {
            values.shrink_to_fit();
            Self::Flat(values)
        }
    }

    fn len(&self) -> usize {
        match self {
            Self::Flat(v) => v.len(),
            Self::Blocked(b) => b.len,
        }
    }

    fn rank(&self, key: K) -> usize {
        match self {
            Self::Flat(v) => v.partition_point(|&k| k < key),
            Self::Blocked(b) => b.rank(key),
        }
    }

    fn at(&self, rank: usize) -> K {
        match self {
            Self::Flat(v) => v[rank],
            Self::Blocked(b) => b.at(rank),
        }
    }

    fn heap_bytes(&self) -> usize {
        match self {
            Self::Flat(v) => v.capacity() * size_of::<K>(),
            Self::Blocked(b) => b.bytes(),
        }
    }
}

#[derive(Default)]
struct RawTopic {
    organic: [Vec<u64>; 3],
    editorial: [Vec<(u64, u64)>; 3],
}

#[derive(Clone)]
struct Topic {
    organic: [Posting<u64>; 3],
    editorial: [Posting<(u64, u64)>; 3],
}

#[derive(Clone)]
struct TopicIndex {
    topics: Vec<Topic>,
}

impl TopicIndex {
    fn build(books: &[Book], masks: &[u16], blocked: bool) -> Self {
        assert_eq!(books.len(), masks.len());
        let mut raw: Vec<_> = (0..TOPICS).map(|_| RawTopic::default()).collect();
        for (&book, &mask) in books.iter().zip(masks) {
            let Some(tier) = min_tier(book) else {
                continue;
            };
            for (term, topic) in raw.iter_mut().enumerate() {
                if mask & (1 << term) == 0 {
                    continue;
                }
                if book.campaign == 0 {
                    topic.organic[tier].push(book.id);
                } else {
                    topic.editorial[tier].push((book.campaign, book.id));
                }
            }
        }
        let topics = raw
            .into_iter()
            .map(|r| Topic {
                organic: r.organic.map(|v| Posting::new(v, blocked)),
                editorial: r.editorial.map(|v| Posting::new(v, blocked)),
            })
            .collect();
        Self { topics }
    }

    fn bytes(&self) -> usize {
        size_of::<Self>()
            + self.topics.capacity() * size_of::<Topic>()
            + self.topics.iter().map(|t| {
                t.organic.iter().map(Posting::heap_bytes).sum::<usize>()
                    + t.editorial.iter().map(Posting::heap_bytes).sum::<usize>()
            }).sum::<usize>()
    }

    fn organic(&self, mask: u16, level: usize) -> Vec<&Posting<u64>> {
        self.topics.iter().enumerate()
            .filter(|(i, _)| mask & (1 << i) != 0)
            .flat_map(|(_, t)| t.organic[..=level].iter())
            .collect()
    }

    fn editorial(&self, mask: u16, level: usize) -> Vec<&Posting<(u64, u64)>> {
        self.topics.iter().enumerate()
            .filter(|(i, _)| mask & (1 << i) != 0)
            .flat_map(|(_, t)| t.editorial[..=level].iter())
            .collect()
    }
}

// Merge a union of disjoint-tier, possibly overlapping topic lists in one
// cyclic key order. Filter before taking K distinct keys, never after LIMIT.
// Each cursor visits at most its own list once, including the wrap.
fn prefix<K: Copy + Ord>(
    lists: &[&Posting<K>],
    start: K,
    limit: usize,
    mut allowed: impl FnMut(K) -> bool,
    visited: &mut usize,
) -> Vec<K> {
    if limit == 0 {
        return Vec::new();
    }
    let mut positions = vec![0; lists.len()];
    let mut remaining = vec![0; lists.len()];
    let mut heap = BinaryHeap::new();
    for (i, list) in lists.iter().enumerate() {
        let n = list.len();
        if n == 0 {
            continue;
        }
        positions[i] = list.rank(start) % n;
        remaining[i] = n;
        let key = list.at(positions[i]);
        heap.push(Reverse((key < start, key, i)));
    }
    let mut output = Vec::with_capacity(limit);
    let mut last = None;
    while let Some(Reverse((_, key, i))) = heap.pop() {
        *visited += 1;
        if last != Some(key) {
            last = Some(key);
            if allowed(key) {
                output.push(key);
                if output.len() == limit {
                    break;
                }
            }
        }
        remaining[i] -= 1;
        if remaining[i] != 0 {
            positions[i] = (positions[i] + 1) % lists[i].len();
            let next = lists[i].at(positions[i]);
            heap.push(Reverse((next < start, next, i)));
        }
    }
    output
}

// Use the exact global campaign order and hidden-adjusted rotation, not
// a rotation among matched campaigns (which would alter product semantics).
fn campaign_start(index: &TieredIndex, level: usize, bucket: u64, hidden: &[u64])
    -> Option<(u64, u64)>
{
    let campaigns = Union::new(std::array::from_fn(|i| &index.tiers[i].campaigns), level);
    let mut excluded = Vec::new();
    for &id in hidden {
        if let Some(b) = index.book(id)
            && b.campaign != 0 && b.eligible(level as u8)
        {
            excluded.push(campaigns.rank((b.campaign, id)));
        }
    }
    excluded.sort_unstable();
    excluded.dedup();
    let count = campaigns.len() - excluded.len();
    if count == 0 {
        return None;
    }
    let mut position =
        ((u128::from(bucket) * EDITORIAL_LIMIT as u128) % count as u128) as usize;
    for rank in excluded {
        if rank > position {
            break;
        }
        position += 1;
    }
    Some(campaigns.at(position))
}

// A sufficient witness set, not a truncated complete match set:
// first 128 matched campaigns; first 128 strong organic and first 256
// ordinary organic. The existing selector can use at most these reserves.
// The first K overall contains at least K-S entries after removing S
// selected strong IDs, even when some strong IDs lie outside that prefix.
fn bounded_matches(
    index: &TieredIndex,
    topics: &TopicIndex,
    level: usize,
    bucket: u64,
    hidden: &[u64],
    all: u16,
    strong: u16,
) -> (Vec<(u64, bool)>, usize) {
    assert_eq!(strong & !all, 0);
    let mut work = 0;
    let mut witness = BTreeMap::new();
    let allowed = |id| hidden.binary_search(&id).is_err();
    if let Some(start) = campaign_start(index, level, bucket, hidden) {
        for (_, id) in prefix(
            &topics.editorial(all, level),
            start,
            EDITORIAL_LIMIT / 2,
            |(_, id)| allowed(id),
            &mut work,
        ) {
            witness.insert(id, false);
        }
    }
    if let Some((lo, hi)) = index.public.extremes {
        let pivot = lo + ((u128::from(bucket) * u128::from(WALK_STRIDE))
            % u128::from(hi - lo + 1)) as u64;
        for id in prefix(
            &topics.organic(all, level),
            pivot,
            MAX_CANDIDATES / 2,
            allowed,
            &mut work,
        ) {
            witness.insert(id, false);
        }
        for id in prefix(
            &topics.organic(strong, level),
            pivot,
            MAX_CANDIDATES / 4,
            allowed,
            &mut work,
        ) {
            witness.insert(id, true);
        }
    }
    assert!(witness.len() <= EDITORIAL_LIMIT / 2 + MAX_CANDIDATES * 3 / 4);
    (witness.into_iter().collect(), work)
}

fn fixture(n: u64, mixed: bool) -> (Vec<Book>, Vec<u16>) {
    let mut books = Vec::with_capacity(n as usize);
    let mut masks = Vec::with_capacity(n as usize);
    for i in 1..=n {
        books.push(Book {
            id: i * 8192 + 17, // sparse full-width IDs; exceeds u32 at 1M
            created: i % 101,
            campaign: if i % 97 == 0 { (i * 7919) % 1_000_003 + 1 } else { 0 },
            tier: if mixed { (i % 3) as u8 } else { 0 },
            audience: if i % 37 == 0 { 2 } else { 0 },
            public: i % 31 != 0,
            pending_deletion: i % 43 == 0,
        });
        let tests = [
            i % 10_000 == 0, i % 100 == 0, i % 10 == 0, i % 5 != 0,
            i % 3 == 0, i % 11 == 0, i % 7 == 0, i % 13 == 0,
            i % 97 == 0, i % 2 == 0, i % 99991 == 0, false,
        ];
        let mask = tests.iter().enumerate().fold(0_u16, |m, (t, &yes)| {
            if yes { m | (1 << t) } else { m }
        });
        masks.push(mask);
    }
    (books, masks)
}

fn full_matches(books: &[Book], masks: &[u16], all: u16, strong: u16) -> Vec<(u64, bool)> {
    books.iter().zip(masks)
        .filter(|(_, mask)| **mask & all != 0)
        .map(|(b, mask)| (b.id, mask & strong != 0))
        .collect()
}

fn median(mut v: Vec<u128>) -> u128 {
    v.sort_unstable();
    v[v.len()/2]
}

#[test]
fn topic_prefix_wrap_overlap_exclusions() {
    for blocked in [false, true] {
        let a = Posting::new(vec![1, 4, 7, 9], blocked);
        let b = Posting::new(vec![2, 4, 7, 10], blocked);
        let mut visited = 0;
        assert_eq!(
            prefix(&[&a,&b], 6, 4, |k| k != 9, &mut visited),
            vec![7,10,1,2]
        );
        assert!(visited <= a.len()+b.len());
        let mut visited = 0;
        assert_eq!(
            prefix(&[&a,&b], 11, 99, |_| true, &mut visited),
            vec![1,2,4,7,9,10]
        );
        assert_eq!(visited, a.len()+b.len());
    }
}

#[test]
#[ignore = "isolated CPU-only evidence at 100k or 1M"]
fn home_topic_memory_bounded_prefix_parity() {
    let n: u64 = std::env::var("HOME_TOPIC_BOOKS").unwrap().parse().unwrap();
    assert!([100_000,1_000_000].contains(&n));
    let cases: [(&str,u16,u16,usize,u64,usize); 16] = [
        ("neutral",0,0,0,0,0),
        ("rare",1,1,2,7,0),
        ("one_percent",2,2,1,1000,0),
        ("ten_percent",4,4,2,17,0),
        ("dense",8,8,2,17,0),
        ("dense_basic",8,8,0,u64::MAX,0),
        ("dense_rare_strong",9,1,2,31,0),
        ("overlap",0b1111111,0b100001,1,1000,0),
        ("all_terms",0x0fff,0x017,2,77,0),
        ("absent",1<<11,1<<11,2,12,0),
        ("campaign_only",1<<8,1<<8,2,99,0),
        ("rare_all_hidden",1,1,2,19,2),
        ("dense_hide_4096",8,8,2,u64::MAX,1),
        ("excluded_periodic",0x01ff,0x11,1,17,3),
        ("unit_only",0x007e,0,2,301,1),
        ("low_inventory",1<<10,1<<10,0,u64::MAX,1),
    ];
    let mut exact = 0;
    for mixed in [false,true] {
        let (books,masks) = fixture(n,mixed);
        let base = TieredIndex::build(&books);
        let start = Instant::now();
        let flat = TopicIndex::build(&books,&masks,false);
        let flat_build = start.elapsed().as_micros();
        let start = Instant::now();
        let blocked = TopicIndex::build(&books,&masks,true);
        let blocked_build = start.elapsed().as_micros();
        println!(
            "HOME_TOPIC_MEMORY_BUILD books={n} mixed={mixed} base_bytes={} flat_bytes={} blocked_bytes={} flat_build_us={flat_build} blocked_build_us={blocked_build}",
            base.bytes(),flat.bytes(),blocked.bytes()
        );
        for &(name,all,strong,level,bucket,hide) in &cases {
            let hidden: Vec<_> = books.iter().zip(&masks).enumerate()
                .filter(|(i,(_,mask))| match hide {
                    1 => *i < 4096,
                    2 => **mask & 1 != 0,
                    3 => **mask & (1<<7) != 0,
                    _ => false,
                }).map(|(_, (b,_))| b.id).collect();
            let complete = full_matches(&books,&masks,all,strong);
            let expected = preferred_reference(&books,level as u8,bucket,&hidden,&complete);
            let actual = base.select_preferred(level,bucket,&hidden,&complete);
            assert_eq!(actual,expected,"complete selector: {name}");
            let mut timings: [Vec<u128>;3] = std::array::from_fn(|_| Vec::new());
            let mut visits = [0;2];
            let mut witnesses = [0;2];
            for rep in 0..3 {
                for step in 0..3 {
                    let arm = (rep+step)%3;
                    let start = Instant::now();
                    let actual = if arm==0 {
                        let matched = full_matches(black_box(&books),&masks,all,strong);
                        base.select_preferred(level,bucket,&hidden,&matched)
                    } else {
                        let index = if arm==1 {&flat} else {&blocked};
                        let (matched,work) = bounded_matches(&base,index,level,bucket,&hidden,all,strong);
                        visits[arm-1] = work;
                        witnesses[arm-1] = matched.len();
                        base.select_preferred(level,bucket,&hidden,&matched)
                    };
                    timings[arm].push(start.elapsed().as_nanos());
                    assert_eq!(actual,expected,"{name} arm={arm}");
                    exact += 1;
                }
            }
            println!(
                "HOME_TOPIC_MEMORY_CASE books={n} mixed={mixed} case={name} level={level} hidden={} full_matches={} flat_witness={} blocked_witness={} flat_visits={} blocked_visits={} scan_ns={} flat_ns={} blocked_ns={} candidates={}",
                hidden.len(),complete.len(),witnesses[0],witnesses[1],visits[0],visits[1],
                median(std::mem::take(&mut timings[0])),median(std::mem::take(&mut timings[1])),
                median(std::mem::take(&mut timings[2])),expected.0.len()+expected.1.len()
            );
        }
    }
    assert_eq!(exact, 288);
    println!("HOME_TOPIC_MEMORY_PARITY_OK books={n} exact={exact}");
}

mod delta;
