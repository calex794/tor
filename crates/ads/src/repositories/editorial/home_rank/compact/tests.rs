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

// Deliberately simple independent oracle: scan and sort all fixture rows,
// rather than using the compact directory, rank or bounded cursors.
fn preferred_reference(
    books: &[Book],
    level: u8,
    bucket: u64,
    hidden: &[u64],
    matched: &[(u64, bool)],
) -> (Vec<u64>, Vec<u64>) {
    let allowed = |b: &&Book| b.eligible(level) && hidden.binary_search(&b.id).is_err();
    let mut campaigns: Vec<_> = books
        .iter()
        .filter(allowed)
        .filter(|b| b.campaign != 0)
        .collect();
    campaigns.sort_unstable_by_key(|b| (b.campaign, b.id));
    if !campaigns.is_empty() {
        let start =
            ((u128::from(bucket) * EDITORIAL_LIMIT as u128) % campaigns.len() as u128) as usize;
        campaigns.rotate_left(start);
    }
    let relevant = |id| matched.binary_search_by_key(&id, |p| p.0).ok();
    let mut editorial: Vec<_> = campaigns
        .iter()
        .filter(|b| relevant(b.id).is_some())
        .take(EDITORIAL_LIMIT / 2)
        .map(|b| b.id)
        .collect();
    let extra: Vec<_> = campaigns
        .iter()
        .filter(|b| !editorial.contains(&b.id))
        .take(EDITORIAL_LIMIT - editorial.len())
        .map(|b| b.id)
        .collect();
    editorial.extend(extra);

    let slots = MAX_CANDIDATES - editorial.len();
    let mut pool: Vec<_> = books
        .iter()
        .filter(allowed)
        .filter(|b| b.campaign == 0)
        .collect();
    pool.sort_unstable_by_key(|b| b.id);
    let bounds = books
        .iter()
        .find(|b| b.public)
        .zip(books.iter().rfind(|b| b.public));
    if let Some((lo, hi)) = bounds {
        let pivot = lo.id
            + ((u128::from(bucket) * u128::from(WALK_STRIDE)) % u128::from(hi.id - lo.id + 1))
                as u64;
        let split = pool.partition_point(|b| b.id < pivot);
        pool.rotate_left(split);
    }
    let mut organic: Vec<_> = pool
        .iter()
        .filter(|b| relevant(b.id).is_some_and(|i| matched[i].1))
        .take(slots / 4)
        .map(|b| b.id)
        .collect();
    let extra: Vec<_> = pool
        .iter()
        .filter(|b| relevant(b.id).is_some() && !organic.contains(&b.id))
        .take(slots / 2 - organic.len())
        .map(|b| b.id)
        .collect();
    organic.extend(extra);
    let mut recent = pool.clone();
    recent.sort_unstable_by_key(|b| Reverse((b.created, b.id)));
    let newest: Vec<_> = recent
        .iter()
        .filter(|b| !organic.contains(&b.id))
        .take(slots / 4)
        .map(|b| b.id)
        .collect();
    organic.extend(newest);
    let rest: Vec<_> = pool
        .iter()
        .filter(|b| !organic.contains(&b.id))
        .take(slots - organic.len())
        .map(|b| b.id)
        .collect();
    organic.extend(rest);
    (editorial, organic)
}

#[test]
fn exact_preferred_pool_matches_independent_full_sort() {
    for size in [0_u64, 10, 300, 2400] {
        let books: Vec<_> = (1..=size)
            .map(|id| Book {
                id: id * 4,
                created: id % 17,
                campaign: if id % 3 != 0 { id + 9000 } else { 0 },
                tier: (id % 3) as u8,
                audience: 0,
                public: id % 13 != 0,
                pending_deletion: id % 19 == 0,
            })
            .collect();
        let index = TieredIndex::build(&books);
        for stride in [1, 2, 7, 101] {
            let matched: Vec<_> = books
                .iter()
                .filter(|b| (b.id / 4) % stride == 0)
                .map(|b| (b.id, b.id % 8 == 0))
                .collect();
            for level in 0..3 {
                for bucket in [0, 7, 1000, u64::MAX] {
                    let hidden: Vec<_> = books.iter().skip(5).step_by(13).map(|b| b.id).collect();
                    assert_eq!(
                        index.select_preferred(level as usize, bucket, &hidden, &matched),
                        preferred_reference(&books, level, bucket, &hidden, &matched)
                    );
                }
            }
        }
    }
}

mod topics;
