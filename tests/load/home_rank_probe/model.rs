//! Deterministic synthetic input; no production data, credentials or ACL cache.
pub const MAX_CANDIDATES: usize = 512;
pub const EDITORIAL_LIMIT: usize = 256;
pub const WALK_STRIDE: u64 = 192;

#[derive(Clone, Copy, Debug)]
pub struct Book {
    pub id: u64,
    pub created: u64,
    // Zero = no live campaign; otherwise the already resolved winning ID.
    pub campaign: u64,
    pub tier: u8,
    pub audience: u8,
    pub public: bool,
    pub pending_deletion: bool,
}

impl Book {
    pub fn eligible(self, level: u8) -> bool {
        self.public
            && !self.pending_deletion
            && self.tier <= level
            && ((self.tier == 0 && self.audience == 0)
                || (self.tier <= 2 && self.tier > 0 && self.audience <= 1))
    }
}

pub struct Viewer {
    pub label: &'static str,
    pub level: u8,
    pub valid: bool,
    pub all_hidden: bool,
    pub hidden: Vec<usize>,
    pub bucket: u64,
}

impl Viewer {
    pub fn allows(&self, index: usize) -> bool {
        self.valid && !self.all_hidden && self.hidden.binary_search(&index).is_err()
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Selection {
    pub editorial: Vec<usize>,
    pub organic: Vec<usize>,
}

pub fn mix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e3779b97f4a7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
    x ^ (x >> 31)
}

pub fn catalogue(n: usize, sparse: bool) -> Vec<Book> {
    (0..n)
        .map(|i| {
            let hash = mix(i as u64);
            let tier = match hash % 100 {
                0..=79 => 0,
                80..=92 => 1,
                93..=97 => 2,
                _ => 3, // unclassified, not eligible at any supported level
            };
            Book {
                id: 3 * i as u64 + 1,
                created: mix(hash) % 4096,
                campaign: if hash.is_multiple_of(37) { (n - i) as u64 } else { 0 },
                tier,
                audience: match (hash >> 12) % 100 {
                    0..=90 => 0,
                    91..=97 => 1,
                    _ => 2,
                },
                public: if sparse { (hash >> 20).is_multiple_of(100) } else { (hash >> 20) % 100 < 96 },
                pending_deletion: (hash >> 28).is_multiple_of(101),
            }
        })
        .collect()
}

pub fn viewers(n: usize) -> Vec<Viewer> {
    let profiles = [
        ("guest", 0, true, false, 0, 1000),
        ("basic", 0, true, false, 1, 1000),
        ("adult", 1, true, false, 7, 1001),
        ("pro", 2, true, false, 13, 1002),
        ("many-hidden", 2, true, false, 75, 1003),
        ("all-hidden", 2, true, true, 0, 1004),
        ("invalid-session", 2, false, false, 0, 1005),
        ("wrap-boundary", 0, true, false, 11, (3 * n.saturating_sub(1) / 192) as u64),
    ];
    profiles
        .into_iter()
        .map(|(label, level, valid, all_hidden, stride, bucket)| Viewer {
            label,
            level,
            valid,
            all_hidden,
            hidden: if stride == 0 {
                Vec::new()
            } else {
                (0..n)
                    .filter(|&i| mix(i as u64 + bucket) % 100 < stride)
                    .collect()
            },
            bucket,
        })
        .collect()
}

// The production pivot's broad bounds exclude held/draft/deleted books,
// but do not depend on the viewer's age or Hide preferences.
pub fn pivot(books: &[Book], bucket: u64) -> u64 {
    let Some(lo) = books.iter().find(|b| b.public).map(|b| b.id) else {
        return 0;
    };
    let hi = books.iter().rfind(|b| b.public).unwrap().id;
    lo + ((u128::from(bucket) * u128::from(WALK_STRIDE))
        % u128::from(hi - lo + 1)) as u64
}

// Keep the original eight stress profiles, plus two realistic small Hide sets.
// Include eligible campaigns and organic books to exercise both pools.
pub fn viewers_with_small_hides(books: &[Book]) -> Vec<Viewer> {
    let mut result = viewers(books.len());
    for (label, per_source, bucket) in [("two-hides", 1, 1000), ("64-hides", 32, 1002)] {
        let mut hidden = Vec::with_capacity(per_source * 2);
        for editorial in [true, false] {
            hidden.extend(books.iter().enumerate()
                .filter(|(_, b)| b.eligible(0) && (b.campaign != 0) == editorial)
                .take(per_source).map(|(i, _)| i));
        }
        hidden.sort_unstable();
        result.push(Viewer {
            label, level: 0, valid: true, all_hidden: false, hidden, bucket,
        });
    }
    result
}
