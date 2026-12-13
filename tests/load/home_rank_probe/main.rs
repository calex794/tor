//! Isolated first-round candidate-selection arena. No runtime integration.
mod bitmap;
mod concurrent;
mod model;
mod pg_bridge;
mod ranked;
mod resident;
mod select;

use bitmap::{BitIndex, CompactIndex};
use model::{Book, MAX_CANDIDATES, Selection, Viewer, catalogue, viewers_with_small_hides};
use ranked::RankedIndex;
use select::{Lists, Orders, reference};
use std::hint::black_box;
use std::mem::size_of;
use std::time::Instant;

const NAMES: [&str; 6] = ["scan", "m4-lists", "m5-orders", "m7-bitmap", "m9a-compact", "m9b-rank"];

struct Arena {
    lists: Lists,
    ordered: Orders,
    bits: BitIndex,
    compact: CompactIndex,
    ranked: RankedIndex,
}

impl Arena {
    fn build(books: &[Book], density: &str) -> Self {
        let start = Instant::now();
        let lists = Lists::build(books);
        println!("build,{},{density},{},-,-,{},{},-", books.len(), NAMES[1], start.elapsed().as_nanos(), lists.bytes());
        let start = Instant::now();
        let ordered = Orders::build(books, 2);
        println!("build,{},{density},{},-,-,{},{},-", books.len(), NAMES[2], start.elapsed().as_nanos(), ordered.bytes());
        let start = Instant::now();
        let bits = BitIndex::build(books);
        println!("build,{},{density},{},-,-,{},{},-", books.len(), NAMES[3], start.elapsed().as_nanos(), bits.bytes());
        let start = Instant::now();
        let compact = CompactIndex::build(books);
        println!("build,{},{density},{},-,-,{},{},-", books.len(), NAMES[4], start.elapsed().as_nanos(), compact.bytes());
        let start = Instant::now();
        let ranked = RankedIndex::build(books);
        println!("build,{},{density},{},-,-,{},{},-", books.len(), NAMES[5], start.elapsed().as_nanos(), ranked.bytes());
        Self { lists, ordered, bits, compact, ranked }
    }

    fn select(&self, arm: usize, books: &[Book], viewer: &Viewer) -> Selection {
        match arm {
            0 => reference(books, viewer),
            1 => self.lists.select(books, viewer),
            2 => self.ordered.select(books, viewer),
            3 => self.bits.select(books, viewer),
            4 => self.compact.select(books, viewer),
            5 => self.ranked.select(books, viewer),
            _ => unreachable!(),
        }
    }
}

fn check(books: &[Book], viewer: &Viewer, selection: &Selection) {
    assert!(selection.editorial.len() <= 256);
    assert!(selection.editorial.len() + selection.organic.len() <= MAX_CANDIDATES);
    let mut all = Vec::new();
    for (source, editorial) in [(&selection.editorial, true), (&selection.organic, false)] {
        for &i in source {
            assert!(books[i].eligible(viewer.level) && viewer.allows(i));
            assert_eq!(books[i].campaign != 0, editorial);
            all.push(i);
        }
    }
    all.sort_unstable();
    assert!(all.windows(2).all(|pair| pair[0] != pair[1]));
}

fn trial(n: usize, sparse: bool) {
    let density = if sparse { "sparse" } else { "dense" };
    let books = catalogue(n, sparse);
    println!("snapshot,{n},{density},all,-,-,0,{},-", books.capacity() * size_of::<Book>());
    let arena = Arena::build(&books, density);
    let readers = viewers_with_small_hides(&books);
    let expected: Vec<_> = readers.iter().map(|v| reference(&books, v)).collect();
    for (viewer, oracle) in readers.iter().zip(&expected) {
        check(&books, viewer, oracle);
        for round in 0..NAMES.len() {
            for offset in 0..NAMES.len() {
                let arm = (offset + round) % NAMES.len();
                let start = Instant::now();
                let selected = black_box(arena.select(arm, black_box(&books), black_box(viewer)));
                let elapsed = start.elapsed().as_nanos();
                assert_eq!(&selected, oracle, "n={n} {density} {} {}", viewer.label, NAMES[arm]);
                println!("read,{n},{density},{},{},{round},{elapsed},-,{}", NAMES[arm], viewer.label,
                    selected.editorial.len() + selected.organic.len());
            }
        }
    }
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--resident") {
        resident::run();
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("--pg-bridge") {
        pg_bridge::run();
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("--concurrent") {
        concurrent::run();
        return;
    }
    println!("kind,n,density,variant,viewer,round,ns,heap_bytes,rows");
    for n in [100_000, 1_000_000] {
        trial(n, false);
        trial(n, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_order_at_word_boundaries_and_empty_catalogue() {
        for n in [0, 1, 63, 64, 65, 127, 128, 129, 513, 4000] {
            for sparse in [false, true] {
                let books = catalogue(n, sparse);
                let arena = Arena::build(&books, "unit");
                for viewer in viewers_with_small_hides(&books) {
                    let expected = reference(&books, &viewer);
                    check(&books, &viewer, &expected);
                    for arm in 1..NAMES.len() {
                        assert_eq!(arena.select(arm, &books, &viewer), expected);
                    }
                }
            }
        }
    }
}
