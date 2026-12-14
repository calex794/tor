//! Evidence only: compare exact 27-byte source payload with normal Entry.
//! All three u64s and both u8 fields keep their full ranges.
use super::*;
use std::cmp::Ordering;

#[derive(Clone, Copy)]
pub(super) struct PackedEntry([u8; 27]);

impl PackedEntry {
    fn word(&self, offset: usize) -> u64 {
        u64::from_le_bytes(self.0[offset..offset + 8].try_into().unwrap())
    }

    fn id(&self) -> u64 {
        self.word(0)
    }
}

impl SourceEntry for PackedEntry {
    fn from_book(book: Book) -> Self {
        let mut bytes = [0; 27];
        bytes[..8].copy_from_slice(&book.id.to_le_bytes());
        bytes[8..16].copy_from_slice(&book.created.to_le_bytes());
        bytes[16..24].copy_from_slice(&book.campaign.to_le_bytes());
        bytes[24] = book.tier;
        bytes[25] = book.audience;
        bytes[26] = u8::from(book.public) | (u8::from(book.pending_deletion) << 1);
        Self(bytes)
    }

    fn book(self) -> Book {
        Book {
            id: self.word(0),
            created: self.word(8),
            campaign: self.word(16),
            tier: self.0[24],
            audience: self.0[25],
            public: self.0[26] & 1 != 0,
            pending_deletion: self.0[26] & 2 != 0,
        }
    }
}

impl PartialEq for PackedEntry {
    fn eq(&self, other: &Self) -> bool {
        self.id() == other.id()
    }
}
impl Eq for PackedEntry {}
impl PartialOrd for PackedEntry {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for PackedEntry {
    fn cmp(&self, other: &Self) -> Ordering {
        self.id().cmp(&other.id())
    }
}

fn roundtrips() {
    assert_eq!(std::mem::size_of::<PackedEntry>(), 27);
    let mut cases = 0;
    for tier in 0..=u8::MAX {
        for audience in 0..=u8::MAX {
            for public in [false, true] {
                for pending_deletion in [false, true] {
                    let b = Book {
                        id: 42, created: i64::MAX as u64, campaign: u64::MAX,
                        tier, audience, public, pending_deletion,
                    };
                    assert_eq!(fields(PackedEntry::from_book(b).book()), fields(b));
                    cases += 1;
                }
            }
        }
    }
    let edges = [0, 1, (1 << 32) - 1, 1 << 32, i64::MAX as u64, 1 << 63, u64::MAX];
    for id in edges {
        for created in edges {
            for campaign in edges {
                for public in [false, true] {
                    for pending_deletion in [false, true] {
                        let b = Book {
                            id, created, campaign, tier: u8::MAX, audience: u8::MAX,
                            public, pending_deletion,
                        };
                        assert_eq!(fields(PackedEntry::from_book(b).book()), fields(b));
                        cases += 1;
                    }
                }
            }
        }
    }
    for a in edges {
        for b in edges {
            assert_eq!(PackedEntry::key(a).cmp(&PackedEntry::key(b)), a.cmp(&b));
        }
    }
    assert_eq!(cases, 263516);
    println!("HOME_MATRAS_PACKED_ROUNDTRIP_OK cases={cases} normal_bytes={} packed_bytes={}",
        std::mem::size_of::<Entry>(), std::mem::size_of::<PackedEntry>());
}

fn verify_both(books: &[Book], ranked: &RankedIndex, flat: &TieredIndex,
               normal: &WholeIndex<Entry>, packed: &WholeIndex<PackedEntry>) -> usize {
    let a = parity(books, ranked, flat, normal);
    let b = parity(books, ranked, flat, packed);
    assert_eq!(a, b);
    a
}

fn read_pair(label: &str, n: usize, books: &[Book], normal: &WholeIndex<Entry>,
             packed: &WholeIndex<PackedEntry>) {
    let hides = hide_cases(books);
    for level in 0..3 {
        for h in [0, 2, 3, 4] {
            let hidden = &hides[h];
            let mut times = [Vec::new(), Vec::new()];
            for repeat in 0..5 {
                for arm in 0..2 {
                    let variant = (arm + repeat) % 2;
                    let start = Instant::now();
                    for i in 0..32_u64 {
                        let bucket = i.wrapping_mul(7919).wrapping_add(17);
                        let result = if variant == 0 {
                            normal.select(level, bucket, hidden, true, false)
                        } else {
                            packed.select(level, bucket, hidden, true, false)
                        };
                        black_box(result);
                    }
                    times[variant].push(start.elapsed().as_nanos() / 32);
                }
            }
            let [normal_ns, packed_ns] = times.map(|mut times| median(&mut times));
            println!("HOME_MATRAS_PACKED_READ books={n} fixture={label} level={level} hide={} normal_ns={normal_ns} packed_ns={packed_ns}", hidden.len());
        }
    }
}

fn run_packed(label: &str, mut books: Vec<Book>) -> usize {
    let n = books.len();
    let mut ranked = RankedIndex::build(&books);
    let mut flat = TieredIndex::build(&books);
    let mut normal = WholeIndex::<Entry>::build(&books);
    let mut packed = WholeIndex::<PackedEntry>::build(&books);
    let mut cases = verify_both(&books, &ranked, &flat, &normal, &packed);
    let mut peak_normal = normal.bytes(&mut HashSet::new());
    let mut peak_packed = packed.bytes(&mut HashSet::new());
    let mut peak_normal_pair = peak_normal;
    let mut peak_packed_pair = peak_packed;
    println!("HOME_MATRAS_PACKED_BUILD books={n} fixture={label} normal_bytes={peak_normal} packed_bytes={peak_packed}");
    read_pair(label, n, &books, &normal, &packed);
    let sizes = [1, 1, 64, 512, 1024, 1, 1];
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
            vec![(1, None)]
        };
        let old_expected = baseline(&books, &ranked, 2, 7, &[], true, false);
        let mut times = [Vec::new(), Vec::new()];
        let mut next_normal = None;
        let mut next_packed = None;
        for repeat in 0..5 {
            for arm in 0..2 {
                let start = Instant::now();
                if (arm + repeat) % 2 == 0 {
                    let result = normal.updated(&edits);
                    times[0].push(start.elapsed().as_nanos());
                    if repeat == 4 { next_normal = Some(result); } else { black_box(&result); }
                } else {
                    let result = packed.updated(&edits);
                    times[1].push(start.elapsed().as_nanos());
                    if repeat == 4 { next_packed = Some(result); } else { black_box(&result); }
                }
            }
        }
        let (a, aw) = next_normal.unwrap();
        let (b, bw) = next_packed.unwrap();
        check_membership(&books, &flat, &normal);
        check_membership(&books, &flat, &packed);
        assert_eq!(normal.select(2, 7, &[], true, false), old_expected);
        assert_eq!(packed.select(2, 7, &[], true, false), old_expected);
        flat = flat.updated(&edits).0;
        apply(&mut books, &edits);
        ranked = RankedIndex::build(&books);
        cases += verify_both(&books, &ranked, &flat, &a, &b);
        let mut seen_a = HashSet::new();
        let mut seen_b = HashSet::new();
        let ap = normal.bytes(&mut seen_a) + a.bytes(&mut seen_a);
        let bp = packed.bytes(&mut seen_b) + b.bytes(&mut seen_b);
        let ab = a.bytes(&mut HashSet::new());
        let bb = b.bytes(&mut HashSet::new());
        peak_normal = peak_normal.max(ab);
        peak_packed = peak_packed.max(bb);
        peak_normal_pair = peak_normal_pair.max(ap);
        peak_packed_pair = peak_packed_pair.max(bp);
        let [normal_ns, packed_ns] = times.map(|mut times| median(&mut times));
        println!("HOME_MATRAS_PACKED_UPDATE books={n} fixture={label} step={step} keys={} normal_ns={normal_ns} packed_ns={packed_ns} normal_nodes={} packed_nodes={} normal_entries={} packed_entries={} normal_bytes={ab} packed_bytes={bb} normal_pair_bytes={ap} packed_pair_bytes={bp}",
            edits.len(), aw.nodes, bw.nodes, aw.entries, bw.entries);
        normal = a;
        packed = b;
    }
    read_pair(label, n, &books, &normal, &packed);
    println!("HOME_MATRAS_PACKED_PARITY_OK books={n} fixture={label} cases={cases} max_normal_bytes={peak_normal} max_packed_bytes={peak_packed} max_normal_pair_bytes={peak_normal_pair} max_packed_pair_bytes={peak_packed_pair} packed_budget_ok={}", peak_packed <= 64 * 1024 * 1024);
    cases
}

#[test]
#[ignore = "only exact diagnostic branch"]
fn packed_source_parity_and_cost() {
    assert_eq!(std::env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
    assert_eq!(std::env::var("GITHUB_EVENT_NAME").as_deref(), Ok("pull_request"));
    assert_eq!(std::env::var("GITHUB_REPOSITORY").as_deref(), Ok("calex794/tor"));
    assert_eq!(std::env::var("GITHUB_HEAD_REF").as_deref(), Ok("i/tor-home-matras-packed-01"));
    let n: usize = std::env::var("HOME_INDEX_BOOKS").unwrap().parse().unwrap();
    assert!([100_000, 1_000_000].contains(&n));
    roundtrips();
    let balanced: Vec<_> = (1..=n as u64).map(|i| book(i * 4)).collect();
    let mut dense = balanced.clone();
    for b in &mut dense {
        b.tier = 0;
        b.audience = 0;
        b.campaign = 0;
        b.public = true;
        b.pending_deletion = false;
    }
    let mut cases = run_packed("balanced", balanced);
    cases += run_packed("all_basic_organic", dense);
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
        let a = WholeIndex::<Entry>::build(&sample);
        let b = WholeIndex::<PackedEntry>::build(&sample);
        cases += verify_both(&sample, &r, &f, &a, &b);
    }
    assert_eq!(cases, 1925);
    println!("HOME_MATRAS_PACKED_ALL_OK books={n} cases_per_arm={cases}");
}
