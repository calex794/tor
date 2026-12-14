//! Production compact implementation against the independent dense selector.
use super::super::{model::Viewer, ranked::RankedIndex};
use super::*;

fn compare(books: &[Book], index: &TieredIndex) {
    index.check();
    let dense = RankedIndex::build(books);
    assert!(dense.bytes() > 0);
    for level in 0..3 {
        for bucket in [0, 7, 1000, u64::MAX] {
            for n in [0, 64, 65, 4096] {
                let hidden: Vec<_> = books.iter().take(n).map(|book| book.id).collect();
                let viewer = Viewer {
                    level,
                    valid: true,
                    all_hidden: false,
                    bucket,
                    hidden: (0..hidden.len()).collect(),
                };
                let expected = dense.select(books, &viewer);
                assert_eq!(
                    index.select(level as usize, bucket, &hidden, true, false),
                    (
                        expected.editorial.iter().map(|&i| books[i].id).collect(),
                        expected.organic.iter().map(|&i| books[i].id).collect()
                    )
                );
            }
        }
    }
}

#[test]
fn exact_compact_delta_and_old_generation() {
    let mut books: Vec<_> = (1..=6000)
        .map(|id| Book {
            id: id * 4,
            created: id % 17,
            campaign: if id % 7 == 0 { id } else { 0 },
            tier: (id % 3) as u8,
            audience: 0,
            public: id % 13 != 0,
            pending_deletion: id % 19 == 0,
        })
        .collect();
    let old = TieredIndex::build(&books);
    compare(&books, &old);
    let retained = old.select(2, 7, &[], true, false);
    let mut edits = Vec::new();
    for book in books.iter_mut().step_by(7) {
        book.created += 1000;
        book.tier = (book.tier + 1) % 3;
        book.public = !book.public;
        edits.push((book.id, Some(*book)));
    }
    let next = old.apply(&edits);
    assert_eq!(old.select(2, 7, &[], true, false), retained);
    compare(&books, &next);
}
