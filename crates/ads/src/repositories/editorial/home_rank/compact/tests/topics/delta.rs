//! Evidence only: apply exact thematic changes to immutable source generations.
use super::*;

#[derive(Clone, Copy)]
struct Edit {
    id: u64,
    before: Option<(Book, u16)>,
    after: Option<(Book, u16)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Key {
    Organic(usize, u64),
    Editorial(usize, (u64, u64)),
}

fn key(row: Option<(Book, u16)>, term: usize) -> Option<Key> {
    let (book, mask) = row?;
    if mask & (1 << term) == 0 {
        return None;
    }
    let level = min_tier(book)?;
    Some(if book.campaign == 0 {
        Key::Organic(level, book.id)
    } else {
        Key::Editorial(level, (book.campaign, book.id))
    })
}

fn blocks<K: Copy + Ord>(p: &mut Posting<K>) -> &mut Blocks<K> {
    match p {
        Posting::Blocked(b) => b,
        Posting::Flat(_) => panic!("delta requires the measured COW representation"),
    }
}

fn update(topic: &mut Topic, key: Key, add: bool, work: &mut Work, changed: &mut [bool; 6]) {
    match key {
        Key::Organic(level, value) => {
            let b = blocks(&mut topic.organic[level]);
            if add {
                b.insert(value, work);
            } else {
                b.remove(value, work);
            }
            changed[level] = true;
        }
        Key::Editorial(level, value) => {
            let b = blocks(&mut topic.editorial[level]);
            if add {
                b.insert(value, work);
            } else {
                b.remove(value, work);
            }
            changed[level + 3] = true;
        }
    }
}

impl TopicIndex {
    fn apply_delta(&self, edits: &[Edit]) -> (Self, usize, usize) {
        assert!(edits.len() <= 1024);
        assert!(edits.windows(2).all(|p| p[0].id < p[1].id));
        let mut next = self.clone();
        let mut work = Work::default();
        let mut changes = 0;
        for (term, topic) in next.topics.iter_mut().enumerate() {
            let mut changed = [false; 6];
            for edit in edits {
                let old = key(edit.before, term);
                let new = key(edit.after, term);
                if old == new {
                    continue;
                }
                if let Some(old) = old {
                    update(topic, old, false, &mut work, &mut changed);
                    changes += 1;
                }
                if let Some(new) = new {
                    update(topic, new, true, &mut work, &mut changed);
                    changes += 1;
                }
            }
            for level in 0..3 {
                if changed[level] {
                    blocks(&mut topic.organic[level]).finish();
                }
                if changed[level + 3] {
                    blocks(&mut topic.editorial[level]).finish();
                }
            }
        }
        (next, work.touched, changes)
    }
}

// Compare every member of each ordered list, independent of leaf boundaries.
fn equal_posting<K: Copy + Ord + std::fmt::Debug>(left: &Posting<K>, right: &Posting<K>) {
    assert_eq!(left.len(), right.len());
    for i in 0..left.len() {
        assert_eq!(left.at(i), right.at(i));
    }
}

fn equal_topics(left: &TopicIndex, right: &TopicIndex) {
    for (a, b) in left.topics.iter().zip(&right.topics) {
        for tier in 0..3 {
            equal_posting(&a.organic[tier], &b.organic[tier]);
            equal_posting(&a.editorial[tier], &b.editorial[tier]);
        }
    }
}

// Count shared immutable leaf identities, not equal-valued copies.
fn shared<K: Copy + Ord>(a: &Posting<K>, b: &Posting<K>) -> (usize, usize) {
    let (Posting::Blocked(a), Posting::Blocked(b)) = (a, b) else {
        panic!("blocked only");
    };
    let mut i = 0;
    let mut reused = 0;
    for leaf in &b.leaves {
        while i < a.leaves.len() && a.leaves[i][0] < leaf[0] {
            i += 1;
        }
        if i < a.leaves.len() && Arc::ptr_eq(leaf, &a.leaves[i]) {
            reused += 1;
        }
    }
    (reused, b.leaves.len())
}

fn shared_topics(old: &TopicIndex, next: &TopicIndex) -> (usize, usize) {
    let mut totals = (0, 0);
    for (a, b) in old.topics.iter().zip(&next.topics) {
        for tier in 0..3 {
            for (reuse, count) in [
                shared(&a.organic[tier], &b.organic[tier]),
                shared(&a.editorial[tier], &b.editorial[tier]),
            ] {
                totals.0 += reuse;
                totals.1 += count;
            }
        }
    }
    totals
}

fn make_edits(books: &[Book], masks: &[u16], count: usize, mode: usize) -> Vec<Edit> {
    let mut edits = Vec::new();
    // The previous hold case edits the same spaced IDs. For actual deletion,
    // deliberately select eligible books with nonempty memberships instead
    // of deleting only already-excluded rows.
    let deletable: Vec<_> = if mode == 5 {
        books.iter().zip(masks).enumerate()
            .filter(|(_, (book, mask))| min_tier(**book).is_some() && **mask != 0)
            .map(|(i, _)| i).collect()
    } else {
        Vec::new()
    };
    if mode == 5 {
        assert!(deletable.len() >= count);
    }
    for i in 0..count {
        let j = if mode == 5 {
            deletable[i * deletable.len() / count]
        } else {
            (i * books.len() / count + 11) % books.len()
        };
        let old = (books[j], masks[j]);
        let (mut book, mut mask) = old;
        let mut before = Some(old);
        let mut after = None;
        match mode {
            0 => {} // numeric + topic no-op, e.g. title-only edit
            1 => mask ^= (1 << 3) | (1 << (i % TOPICS)),
            2 => {
                book.tier = (book.tier + 1) % 3;
                book.audience = if book.audience == 0 { 1 } else { 0 };
            }
            3 => {
                book.campaign = if book.campaign == 0 { book.id } else { 0 };
            }
            4 => {
                book.public = !book.public;
                book.pending_deletion = !book.pending_deletion;
            }
            5 => {} // deletion, no new row
            6 => {
                before = None;
                book.id = books.last().unwrap().id + 8192 * (i as u64 + 1);
                book.public = true;
                book.pending_deletion = false;
                book.audience = 0;
                book.campaign = if i % 2 == 0 { book.id } else { 0 };
                mask = 0b11011;
            }
            7 => {
                mask ^= 0b10011000;
                book.tier = (book.tier + 1) % 3;
                book.created += 1000;
                book.campaign = if book.campaign == 0 { book.id } else { 0 };
                book.public = !book.public;
            }
            _ => panic!("unknown mode"),
        }
        if mode != 5 {
            after = Some((book, mask));
        }
        edits.push(Edit {
            id: book.id,
            before,
            after,
        });
    }
    edits.sort_unstable_by_key(|e| e.id);
    assert!(edits.windows(2).all(|p| p[0].id < p[1].id));
    edits
}

// Independent sorted source oracle. Do not derive expected rows from the
// changed index or its posting keys.
fn apply_source(books: &[Book], masks: &[u16], edits: &[Edit]) -> (Vec<Book>, Vec<u16>) {
    let mut next = Vec::with_capacity(books.len() + edits.len());
    let mut j = 0;
    for edit in edits {
        while j < books.len() && books[j].id < edit.id {
            next.push((books[j], masks[j]));
            j += 1;
        }
        if let Some(before) = edit.before {
            assert_eq!(books[j].id, edit.id);
            assert!(same_book(before.0, books[j]));
            assert_eq!(before.1, masks[j]);
            j += 1;
        } else {
            assert!(j == books.len() || books[j].id > edit.id);
        }
        if let Some(after) = edit.after {
            assert_eq!(after.0.id, edit.id);
            next.push(after);
        }
    }
    next.extend(books[j..].iter().copied().zip(masks[j..].iter().copied()));
    assert!(next.windows(2).all(|p| p[0].0.id < p[1].0.id));
    next.into_iter().unzip()
}

fn select(
    base: &TieredIndex,
    topics: &TopicIndex,
    level: usize,
    bucket: u64,
    hidden: &[u64],
    all: u16,
    strong: u16,
) -> (Vec<u64>, Vec<u64>) {
    let (witness, _) = bounded_matches(base, topics, level, bucket, hidden, all, strong);
    base.select_preferred(level, bucket, hidden, &witness)
}

#[test]
#[ignore = "isolated CPU-only mutable topic evidence"]
fn home_topic_memory_delta_parity() {
    let n: u64 = std::env::var("HOME_TOPIC_BOOKS").unwrap().parse().unwrap();
    assert!([100_000, 1_000_000].contains(&n));
    let cases = [
        ("title_only_noop", 1, 0),
        ("topic_single", 1, 1),
        ("topic_64", 64, 1),
        ("topic_512", 512, 1),
        ("tier_audience", 64, 2),
        ("campaign", 64, 3),
        ("hold_delete_pending", 512, 4),
        ("remove", 512, 5),
        ("insert", 64, 6),
        ("combined_1024", 1024, 7),
    ];
    let queries = [
        (0, 0, 0, 0),
        (2, 7, 9, 1),
        (1, 1000, 0x7f, 0x21),
        (2, u64::MAX, 0x0fff, 0x17),
    ];
    let mut exact = 0;
    let mut max_bytes = 0;
    for mixed in [false, true] {
        let (mut books, mut masks) = fixture(n, mixed);
        let mut base = TieredIndex::build(&books);
        let mut topics = TopicIndex::build(&books, &masks, true);
        for (name, count, mode) in cases {
            let edits = make_edits(&books, &masks, count, mode);
            let hidden: Vec<_> = books.iter().take(64).map(|b| b.id).collect();
            // The retained generation must remain correct before AND after
            // building the replacement. Keep independent expected results.
            let old_expected: Vec<_> = queries.iter().map(|&(level,bucket,all,strong)| {
                let matched = full_matches(&books,&masks,all,strong);
                preferred_reference(&books,level as u8,bucket,&hidden,&matched)
            }).collect();
            let start = Instant::now();
            let source: Vec<_> = edits.iter().map(|e| (e.id,e.after.map(|r| r.0))).collect();
            let new_base = base.apply(&source);
            let source_us = start.elapsed().as_micros();
            let start = Instant::now();
            let (new_topics,touched,changes) = topics.apply_delta(&edits);
            let topic_us = start.elapsed().as_micros();
            let (reused,leaves) = shared_topics(&topics,&new_topics);
            if mode == 0 {
                assert_eq!((touched,changes),(0,0));
                assert_eq!(reused,leaves);
            }
            if mode == 5 {
                // Every deleted eligible book has at least one posting.
                let expected_removals: usize = edits.iter()
                    .map(|e| e.before.unwrap().1.count_ones() as usize).sum();
                assert!(expected_removals >= count);
                assert_eq!(changes, expected_removals);
            }
            // All oracle preparation excluded from delta time.
            let (new_books,new_masks) = apply_source(&books,&masks,&edits);
            let start = Instant::now();
            let rebuilt = TieredIndex::build(&new_books);
            let rebuilt_topics = TopicIndex::build(&new_books,&new_masks,true);
            let rebuild_us = start.elapsed().as_micros();
            assert_eq!(new_base.len(),new_books.len());
            equal_topics(&new_topics,&rebuilt_topics);
            for (i,&(level,bucket,all,strong)) in queries.iter().enumerate() {
                let matched = full_matches(&new_books,&new_masks,all,strong);
                let expected = preferred_reference(&new_books,level as u8,bucket,&hidden,&matched);
                assert_eq!(select(&base,&topics,level,bucket,&hidden,all,strong),old_expected[i]);
                assert_eq!(select(&new_base,&new_topics,level,bucket,&hidden,all,strong),expected);
                assert_eq!(select(&rebuilt,&rebuilt_topics,level,bucket,&hidden,all,strong),expected);
                exact += 3;
            }
            let bytes = new_base.bytes()+new_topics.bytes();
            max_bytes = max_bytes.max(bytes);
            println!(
                "HOME_TOPIC_DELTA books={n} mixed={mixed} case={name} edits={count} membership_changes={changes} topic_touched={touched} shared_leaves={reused} leaves={leaves} source_us={source_us} topic_us={topic_us} rebuild_us={rebuild_us} bytes={bytes}"
            );
            // Advance both structures together, only after full parity.
            books = new_books;
            masks = new_masks;
            base = new_base;
            topics = new_topics;
        }
    }
    assert_eq!(exact, 240);
    println!("HOME_TOPIC_DELTA_PARITY_OK books={n} exact={exact} max_bytes={max_bytes}");
}
