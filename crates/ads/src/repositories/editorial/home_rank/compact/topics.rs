//! Exact PostgreSQL text labels. Genre, tag and fandom are separate namespaces.
use super::{min_tier, Blocks, Book, TieredIndex};
use std::collections::BTreeMap;
use std::sync::Arc;
use tor_contracts::recommendation::ReaderInterests;

mod selection;

pub type Labels = [Vec<String>; 3];
pub type ByBook = BTreeMap<u64, Labels>;

#[derive(Default)]
struct Raw {
    organic: [Vec<u64>; 3],
    editorial: [Vec<(u64, u64)>; 3],
}

#[derive(Clone)]
struct Topic {
    organic: [Blocks<u64>; 3],
    editorial: [Blocks<(u64, u64)>; 3],
}

impl From<Raw> for Topic {
    fn from(raw: Raw) -> Self {
        Self {
            organic: raw.organic.map(Blocks::build),
            editorial: raw.editorial.map(Blocks::build),
        }
    }
}

#[derive(Default)]
pub struct Builder {
    terms: [BTreeMap<String, Raw>; 3],
    payload: usize,
}

// Allow for both Arc headers, text, map key and value, directory slack and alignment.
// The admission metric is an allocation model, not process RSS.
const PER_LABEL: usize = size_of::<Topic>() + 160;

impl Builder {
    pub fn push(&mut self, book: Book, labels: Labels, budget: usize) -> Option<()> {
        let Some(tier) = min_tier(book) else {
            return Some(());
        };
        for (dict, mut fields) in self.terms.iter_mut().zip(labels) {
            fields.sort_unstable();
            fields.dedup();
            for label in fields {
                let raw = dict.entry(label).or_insert_with_key(|key| {
                    self.payload = self.payload.saturating_add(PER_LABEL + key.len());
                    Raw::default()
                });
                if book.campaign == 0 {
                    raw.organic[tier].push(book.id);
                    self.payload = self.payload.checked_add(8)?;
                } else {
                    raw.editorial[tier].push((book.campaign, book.id));
                    self.payload = self.payload.checked_add(16)?;
                }
                if self.payload > budget {
                    return None;
                }
            }
        }
        Some(())
    }

    pub fn finish(self) -> TopicIndex {
        TopicIndex {
            terms: self.terms.map(|dict| {
                dict.into_iter()
                    .map(|(key, raw)| (Arc::from(key), Arc::new(Topic::from(raw))))
                    .collect()
            }),
        }
    }
}

#[derive(Clone)]
pub struct TopicIndex {
    terms: [BTreeMap<Arc<str>, Arc<Topic>>; 3],
}

#[derive(Default)]
struct Changes {
    organic: [BTreeMap<u64, bool>; 3],
    editorial: [BTreeMap<(u64, u64), bool>; 3],
}

type Batch<'a> = [BTreeMap<&'a str, Changes>; 3];

fn record<'a>(batch: &mut Batch<'a>, book: Book, labels: &'a Labels, present: bool) {
    let Some(tier) = min_tier(book) else { return };
    for (dict, fields) in batch.iter_mut().zip(labels) {
        for label in fields {
            let changes = dict.entry(label).or_default();
            if book.campaign == 0 {
                changes.organic[tier].insert(book.id, present);
            } else {
                changes.editorial[tier].insert((book.campaign, book.id), present);
            }
        }
    }
}

impl Topic {
    fn edit(&mut self, changes: Changes) -> Option<()> {
        for i in 0..3 {
            if !changes.organic[i].is_empty() {
                self.organic[i] = self.organic[i].batch(&changes.organic[i])?;
            }
            if !changes.editorial[i].is_empty() {
                self.editorial[i] = self.editorial[i].batch(&changes.editorial[i])?;
            }
        }
        Some(())
    }

    fn is_empty(&self) -> bool {
        self.organic.iter().all(|l| l.len == 0) && self.editorial.iter().all(|l| l.len == 0)
    }
}

impl TopicIndex {
    pub fn bytes(&self) -> usize {
        size_of::<Self>()
            + self
                .terms
                .iter()
                .flatten()
                .map(|(key, t)| {
                    PER_LABEL
                        + key.len()
                        + t.organic.iter().map(Blocks::bytes).sum::<usize>()
                        + t.editorial.iter().map(Blocks::bytes).sum::<usize>()
                })
                .sum::<usize>()
    }

    pub fn apply(
        self: &Arc<Self>,
        source: &TieredIndex,
        edits: &[(u64, Option<Book>)],
        before: &ByBook,
        after: &ByBook,
    ) -> Option<Arc<Self>> {
        let mut batch = Batch::default();
        for &(id, new) in edits {
            let old = source.book(id);
            let current = after.get(&id);
            if current.is_some() != new.is_some() {
                return None;
            }
            // A campaign/audience-only event has no book preimage.
            let prior = before.get(&id).or(current);
            let membership = |b: Book| min_tier(b).map(|tier| (tier, b.campaign));
            if old.and_then(membership) == new.and_then(membership) && prior == current {
                continue;
            }
            if let Some(b) = old {
                record(&mut batch, b, prior?, false);
            }
            if let Some(b) = new {
                record(&mut batch, b, current?, true);
            }
        }
        if batch.iter().all(BTreeMap::is_empty) {
            return Some(self.clone());
        }
        let mut next = self.as_ref().clone();
        for (dict, changes) in next.terms.iter_mut().zip(batch) {
            for (term, updates) in changes {
                let topic = dict
                    .entry(Arc::from(term))
                    .or_insert_with(|| Arc::new(Topic::from(Raw::default())));
                Arc::make_mut(topic).edit(updates)?;
                if topic.is_empty() {
                    dict.remove(term);
                }
            }
        }
        Some(Arc::new(next))
    }

    fn lists<'a, K: Copy + Ord>(
        &'a self,
        fields: [&[String]; 3],
        level: usize,
        project: impl Fn(&Topic) -> &[Blocks<K>; 3],
    ) -> Vec<&'a Blocks<K>> {
        let mut lists = Vec::new();
        for (dict, terms) in self.terms.iter().zip(fields) {
            for term in terms {
                if let Some(t) = dict.get(term.as_str()) {
                    lists.extend(project(t)[..=level].iter().filter(|l| l.len > 0));
                }
            }
        }
        lists
    }

    pub fn matches(
        &self,
        index: &TieredIndex,
        level: usize,
        bucket: u64,
        hidden: &[u64],
        interests: &ReaderInterests,
    ) -> Vec<(u64, bool)> {
        let all = [interests.genres(), interests.tags(), interests.fandoms()];
        if all.iter().all(|terms| terms.is_empty()) {
            return Vec::new();
        }
        let strong = interests.strong_topics();
        selection::bounded_matches(
            index,
            self,
            level,
            bucket,
            hidden,
            all,
            strong.each_ref().map(Vec::as_slice),
        )
    }
}
