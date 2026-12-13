//! Exact synthetic mixed-pool selection. All indices are local dense ordinals.
use super::model::{Book, Selection, EDITORIAL_LIMIT, MAX_CANDIDATES};

pub struct Orders {
    pub campaigns: Vec<usize>,
    pub recent: Vec<usize>,
    pub by_id: Vec<usize>,
    pub lo: u64,
    pub hi: u64,
}

impl Orders {
    pub fn build(books: &[Book], level: u8) -> Self {
        let mut campaigns = Vec::new();
        let mut by_id = Vec::new();
        for (i, book) in books.iter().enumerate() {
            if book.eligible(level) {
                if book.campaign == 0 {
                    by_id.push(i);
                } else {
                    campaigns.push(i);
                }
            }
        }
        campaigns.sort_unstable_by_key(|&i| books[i].campaign);
        let mut recent = by_id.clone();
        recent.sort_unstable_by_key(|&i| std::cmp::Reverse((books[i].created, books[i].id)));
        Self {
            campaigns,
            recent,
            by_id,
            lo: books.iter().find(|b| b.public).map_or(0, |b| b.id),
            hi: books.iter().rfind(|b| b.public).map_or(0, |b| b.id),
        }
    }
}

pub fn assemble(
    campaigns: impl Iterator<Item = usize>,
    recent: impl Iterator<Item = usize>,
    walk: impl Iterator<Item = usize>,
    bucket: u64,
) -> Selection {
    let mut active: Vec<_> = campaigns.collect();
    if !active.is_empty() {
        let offset =
            ((u128::from(bucket) * EDITORIAL_LIMIT as u128) % active.len() as u128) as usize;
        active.rotate_left(offset);
        active.truncate(EDITORIAL_LIMIT);
    }
    assemble_organic(active, recent, walk)
}

// Use only with the already rotated, capped editorial pool.
pub fn assemble_organic(
    active: Vec<usize>,
    recent: impl Iterator<Item = usize>,
    walk: impl Iterator<Item = usize>,
) -> Selection {
    assert!(active.len() <= EDITORIAL_LIMIT);
    let slots = MAX_CANDIDATES - active.len();
    let mut organic: Vec<_> = recent.take(slots / 4).collect();
    let rest = slots - organic.len();
    let extra: Vec<_> = walk.filter(|i| !organic.contains(i)).take(rest).collect();
    organic.extend(extra);
    Selection {
        editorial: active,
        organic,
    }
}
