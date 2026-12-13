//! Exact synthetic mixed-pool selection. All indices are local dense ordinals.
use crate::model::{Book, EDITORIAL_LIMIT, MAX_CANDIDATES, Selection, Viewer, pivot};
use std::mem::size_of;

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

    pub fn split(&self, books: &[Book], bucket: u64) -> usize {
        if self.lo == 0 {
            return 0;
        }
        let pivot = self.lo + ((u128::from(bucket) * 192) % u128::from(self.hi - self.lo + 1)) as u64;
        self.by_id.partition_point(|&i| books[i].id < pivot)
    }

    pub fn bytes(&self) -> usize {
        (self.campaigns.capacity() + self.recent.capacity() + self.by_id.capacity())
            * size_of::<usize>()
    }

    pub fn select(&self, books: &[Book], viewer: &Viewer) -> Selection {
        let allowed = |i: usize| books[i].eligible(viewer.level) && viewer.allows(i);
        if !viewer.valid || viewer.all_hidden {
            return Selection::default();
        }
        let split = self.split(books, viewer.bucket);
        assemble(
            self.campaigns.iter().copied().filter(|&i| allowed(i)),
            self.recent.iter().copied().filter(|&i| allowed(i)),
            self.by_id[split..]
                .iter()
                .chain(&self.by_id[..split])
                .copied()
                .filter(|&i| allowed(i)),
            viewer.bucket,
        )
    }
}

pub struct Lists(pub [Orders; 3]);

impl Lists {
    pub fn build(books: &[Book]) -> Self {
        Self(std::array::from_fn(|level| Orders::build(books, level as u8)))
    }

    pub fn bytes(&self) -> usize {
        self.0.iter().map(Orders::bytes).sum()
    }

    pub fn select(&self, books: &[Book], viewer: &Viewer) -> Selection {
        self.0[usize::from(viewer.level)].select(books, viewer)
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
        let offset = ((u128::from(bucket) * EDITORIAL_LIMIT as u128) % active.len() as u128) as usize;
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
    Selection { editorial: active, organic }
}

// Independent, deliberately simple oracle: full scan then explicit sort keys.
// Do not compare its CPU timing with an actual PostgreSQL HTTP timing.
pub fn reference(books: &[Book], viewer: &Viewer) -> Selection {
    if !viewer.valid || viewer.all_hidden {
        return Selection::default();
    }
    let (mut campaigns, mut organic): (Vec<_>, Vec<_>) = books
        .iter()
        .enumerate()
        .filter(|(i, b)| b.eligible(viewer.level) && viewer.allows(*i))
        .map(|(i, _)| i)
        .partition(|&i| books[i].campaign != 0);
    campaigns.sort_unstable_by_key(|&i| books[i].campaign);
    let count = campaigns.len();
    let mut editorial = Vec::new();
    if count > 0 {
        let start = ((u128::from(viewer.bucket) * 256) % count as u128) as usize;
        for offset in 0..count.min(256) {
            editorial.push(campaigns[(start + offset) % count]);
        }
    }
    let slots = 512 - editorial.len();
    organic.sort_unstable_by_key(|&i| std::cmp::Reverse((books[i].created, books[i].id)));
    let mut selected = organic[..organic.len().min(slots / 4)].to_vec();
    let p = pivot(books, viewer.bucket);
    organic.sort_unstable_by_key(|&i| (books[i].id < p, books[i].id));
    for i in organic {
        if selected.len() == slots {
            break;
        }
        if !selected.contains(&i) {
            selected.push(i);
        }
    }
    Selection { editorial, organic: selected }
}
