//! Dense bitmaps over positions in each sorted index, not sparse database IDs.
use crate::model::{Book, Selection, Viewer};
use crate::select::{Orders, assemble, assemble_organic};
use std::mem::size_of;

struct Bits {
    words: Vec<u64>,
}

impl Bits {
    fn new(order: &[usize], books: &[Book], level: u8) -> Self {
        let mut words = vec![0_u64; order.len().div_ceil(64)];
        for (rank, &i) in order.iter().enumerate() {
            if books[i].eligible(level) {
                words[rank / 64] |= 1_u64 << (rank % 64);
            }
        }
        Self { words }
    }

    fn from(&self, start: usize) -> impl Iterator<Item = usize> + '_ {
        let start_word = start / 64;
        self.words.iter().copied().enumerate().skip(start_word).flat_map(
            move |(word_index, mut word)| {
                if word_index == start_word {
                    word &= u64::MAX << (start % 64);
                }
                std::iter::from_fn(move || {
                    if word == 0 {
                        return None;
                    }
                    let offset = word.trailing_zeros() as usize;
                    word &= word - 1;
                    Some(word_index * 64 + offset)
                })
            },
        )
    }

    fn bytes(&self) -> usize {
        self.words.capacity() * size_of::<u64>()
    }
}

struct Masks {
    campaigns: Bits,
    recent: Bits,
    by_id: Bits,
}

pub struct BitIndex {
    orders: Orders,
    masks: [Masks; 3],
}

impl BitIndex {
    pub fn build(books: &[Book]) -> Self {
        let orders = Orders::build(books, 2);
        let masks = std::array::from_fn(|level| Masks {
            campaigns: Bits::new(&orders.campaigns, books, level as u8),
            recent: Bits::new(&orders.recent, books, level as u8),
            by_id: Bits::new(&orders.by_id, books, level as u8),
        });
        Self { orders, masks }
    }

    pub fn bytes(&self) -> usize {
        self.orders.bytes()
            + self.masks.iter().map(|m| m.campaigns.bytes() + m.recent.bytes() + m.by_id.bytes()).sum::<usize>()
    }

    pub fn select(&self, books: &[Book], viewer: &Viewer) -> Selection {
        if !viewer.valid || viewer.all_hidden {
            return Selection::default();
        }
        let mask = &self.masks[usize::from(viewer.level)];
        let split = self.orders.split(books, viewer.bucket);
        assemble(
            mask.campaigns.from(0).map(|i| self.orders.campaigns[i]).filter(|&i| viewer.allows(i)),
            mask.recent.from(0).map(|i| self.orders.recent[i]).filter(|&i| viewer.allows(i)),
            mask.by_id.from(split)
                .chain(mask.by_id.from(0).take_while(|&i| i < split))
                .map(|i| self.orders.by_id[i])
                .filter(|&i| viewer.allows(i)),
            viewer.bucket,
        )
    }
}

// M9a: compact ordinal arrays; keep the exact M7 masks and algorithm.
// The ordinal is NOT a database ID. Its representable range is checked
// during construction, and the synthetic arena never exceeds 1m rows.
pub struct CompactIndex {
    campaigns: Vec<u32>,
    recent: Vec<u32>,
    by_id: Vec<u32>,
    lo: u64,
    hi: u64,
    masks: [Masks; 3],
}

fn compact(order: Vec<usize>) -> Vec<u32> {
    order
        .into_iter()
        .map(|rank| u32::try_from(rank).expect("ordinal exceeds compact index capacity"))
        .collect()
}

impl CompactIndex {
    pub fn build(books: &[Book]) -> Self {
        let BitIndex { orders, masks } = BitIndex::build(books);
        Self {
            campaigns: compact(orders.campaigns),
            recent: compact(orders.recent),
            by_id: compact(orders.by_id),
            lo: orders.lo,
            hi: orders.hi,
            masks,
        }
    }

    pub fn bytes(&self) -> usize {
        (self.campaigns.capacity() + self.recent.capacity() + self.by_id.capacity())
            * size_of::<u32>()
            + self.masks.iter().map(|m| m.campaigns.bytes() + m.recent.bytes()
                + m.by_id.bytes()).sum::<usize>()
    }

    fn split(&self, books: &[Book], bucket: u64) -> usize {
        if self.lo == 0 {
            return 0;
        }
        let pivot = self.lo + ((u128::from(bucket) * u128::from(crate::model::WALK_STRIDE))
            % u128::from(self.hi - self.lo + 1)) as u64;
        self.by_id.partition_point(|&i| books[i as usize].id < pivot)
    }

    pub fn eligible_campaigns(&self, level: u8) -> impl Iterator<Item = u32> + '_ {
        self.masks[usize::from(level)].campaigns.from(0).map(|i| self.campaigns[i])
    }

    pub fn select(&self, books: &[Book], viewer: &Viewer) -> Selection {
        self.select_with_editorial(books, viewer, None)
    }

    pub fn select_with_editorial(
        &self,
        books: &[Book],
        viewer: &Viewer,
        editorial: Option<Vec<usize>>,
    ) -> Selection {
        if !viewer.valid || viewer.all_hidden {
            return Selection::default();
        }
        let mask = &self.masks[usize::from(viewer.level)];
        let split = self.split(books, viewer.bucket);
        let recent = mask.recent.from(0).map(|i| self.recent[i] as usize)
            .filter(|&i| viewer.allows(i));
        let walk = mask.by_id.from(split)
            .chain(mask.by_id.from(0).take_while(|&i| i < split))
            .map(|i| self.by_id[i] as usize)
            .filter(|&i| viewer.allows(i));
        match editorial {
            Some(active) => assemble_organic(active, recent, walk),
            None => assemble(
                mask.campaigns.from(0).map(|i| self.campaigns[i] as usize)
                    .filter(|&i| viewer.allows(i)),
                recent,
                walk,
                viewer.bucket,
            ),
        }
    }
}
