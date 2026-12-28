use super::*;
use topics::{Builder, ByBook, Labels, TopicIndex};
use tor_contracts::recommendation::ReaderInterests;

fn labels(id: u64) -> Labels {
    let mut fields = [
        vec![format!("g{}", id % 101)],
        vec![format!("t{}", id % 457)],
        vec![format!("f{}", id % 211)],
    ];
    fields[id as usize % 3].push("общее".into());
    if id % 5 < 3 {
        fields[1].extend(["Космос".into(), "Космос".into()]);
    }
    if id % 7 < 2 {
        fields[2].push("世界".into());
    }
    fields
}

fn build(books: &[Book], data: &ByBook) -> Arc<TopicIndex> {
    let mut builder = Builder::default();
    for &b in books {
        builder.push(b, data[&b.id].clone(), 128 << 20).unwrap();
    }
    Arc::new(builder.finish())
}

fn check(books: &[Book], data: &ByBook, index: &TieredIndex, topics: &TopicIndex) {
    for profile in [
        ReaderInterests::with_weighted_topics(
            vec![("g1".into(), 2)],
            vec![("Космос".into(), 1), ("t17".into(), 8)],
            vec![("世界".into(), 5)],
        ),
        ReaderInterests::with_fandoms(vec!["общее".into()], vec!["нет".into()], vec!["f88".into()]),
        ReaderInterests::with_weighted_topics(
            vec![],
            vec![("общее".into(), 8)],
            vec![("новое".into(), 8)],
        ),
    ] {
        let strong = profile.strong_topics();
        let all = [profile.genres(), profile.tags(), profile.fandoms()];
        let full: Vec<_> = books
            .iter()
            .filter_map(|b| {
                let fields = &data[&b.id];
                let has = |terms: [&[String]; 3]| {
                    fields
                        .iter()
                        .zip(terms)
                        .any(|(group, terms)| group.iter().any(|label| terms.contains(label)))
                };
                has(all).then(|| (b.id, has(strong.each_ref().map(Vec::as_slice))))
            })
            .collect();
        for level in 0..3 {
            for bucket in [0, 57, u64::MAX] {
                for n in [0, 4096] {
                    let hidden: Vec<_> = books.iter().take(n).map(|b| b.id).collect();
                    let found = topics.matches(index, level, bucket, &hidden, &profile);
                    assert!(found.len() <= 512);
                    assert_eq!(
                        index.select_preferred(level, bucket, &hidden, &found),
                        preferred_reference(books, level as u8, bucket, &hidden, &full)
                    );
                }
            }
        }
    }
}

#[test]
fn dynamic_terms_match_full_sort_before_and_after_batched_deltas() {
    let books: Vec<_> = (1..=9000)
        .map(|n| Book {
            id: n * 11,
            created: n % 53,
            campaign: if n % 4 == 0 { 10001 - n } else { 0 },
            tier: (n % 3) as u8,
            audience: 0,
            public: n % 29 != 0,
            pending_deletion: false,
        })
        .collect();
    let data: ByBook = books.iter().map(|b| (b.id, labels(b.id))).collect();
    let old = TieredIndex::build(&books);
    let topics = build(&books, &data);
    assert!(topics.bytes() > 0);
    assert!(Builder::default().push(books[0], labels(1), 8).is_none());
    let mut current = data.clone();
    let mut edited = Vec::new();
    let mut changes = Vec::new();
    let mut before = ByBook::new();
    let mut after = ByBook::new();
    for (i, &b) in books.iter().enumerate() {
        if i % 10 != 0 {
            edited.push(b);
            continue;
        }
        before.insert(b.id, data[&b.id].clone());
        if i % 70 == 0 {
            changes.push((b.id, None));
            current.remove(&b.id);
            continue;
        }
        let new = Book {
            tier: (b.tier + 1) % 3,
            campaign: if b.campaign == 0 { 200_000 + b.id } else { 0 },
            ..b
        };
        let fields = current.get_mut(&b.id).unwrap();
        fields[1].clear();
        fields[2].push("новое".into());
        after.insert(b.id, fields.clone());
        edited.push(new);
        changes.push((b.id, Some(new)));
    }
    let next = old.apply(&changes);
    let updated = topics.apply(&old, &changes, &before, &after).unwrap();
    check(&books, &data, &old, &topics);
    check(&edited, &current, &next, &updated);
    check(&edited, &current, &next, &build(&edited, &current));
}

#[test]
fn batch_shares_untouched_leaves_and_rejects_missing_preimages() {
    let old = Blocks::build((0..2048).map(|i| 2 * i).collect());
    let edits = (0..400).map(|i| (i, i % 2 == 1)).collect();
    let next = old.batch(&edits).unwrap();
    next.check();
    assert!(Arc::ptr_eq(&old.leaves[3], &next.leaves[3]));
    assert_eq!(old.at(0), 0);
    assert_eq!(next.at(0), 1);
    assert!(old.batch(&[(3, false)].into()).is_none());
}
