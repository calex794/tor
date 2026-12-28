//! Request-local recommendation inputs, not an advertising identity.
pub const MAX_INTEREST_TERMS: usize = 128;
pub const MAX_TOPIC_WEIGHT: u8 = 8;

/// HOME-V10: 72 base shelf books + 12 completed + 5 ranking + 8 active
/// + 6 continuation + up to 44 promotion/fallback identities = 147.
///
/// Keep a fixed common upper bound for both reservation consumers.
pub const MAX_HOME_RESERVATIONS: usize = 160;

#[derive(Clone, Default, PartialEq, Eq)]
struct WeightedTopics {
    terms: Vec<String>,
    weights: Vec<u8>,
}

impl WeightedTopics {
    fn new(terms: Vec<(String, u8)>) -> Self {
        let mut unique = std::collections::BTreeMap::new();
        for (term, weight) in terms {
            if !term.is_empty() && weight > 0 {
                let value = unique.entry(term).or_insert(0_u8);
                *value = (*value).max(weight.min(MAX_TOPIC_WEIGHT));
            }
        }
        let mut ranked = unique.into_iter().collect::<Vec<_>>();
        ranked.sort_unstable_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        ranked.truncate(MAX_INTEREST_TERMS);
        ranked.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        let (terms, weights) = ranked.into_iter().unzip();
        Self { terms, weights }
    }

    // Reserve indexed retrieval for the strongest non-unit signals only.
    // The unit-only compatibility profile keeps its previous selection path.
    fn strong_terms(&self) -> Vec<String> {
        let strongest = self.weights.iter().copied().max().unwrap_or(0);
        if strongest <= 1 {
            return Vec::new();
        }
        self.terms
            .iter()
            .zip(&self.weights)
            .filter(|&(_, &weight)| weight == strongest)
            .map(|(term, _)| term.clone())
            .collect()
    }

    fn strongest(&self, book_terms: &[String]) -> u8 {
        book_terms
            .iter()
            .filter_map(|term| self.terms.binary_search(term).ok())
            .map(|index| self.weights[index])
            .max()
            .unwrap_or(0)
    }
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct ReaderInterests {
    genres: WeightedTopics,
    tags: WeightedTopics,
    fandoms: WeightedTopics,
}

impl ReaderInterests {
    pub fn new(genres: Vec<String>, tags: Vec<String>) -> Self {
        Self::with_fandoms(genres, tags, Vec::new())
    }

    pub fn with_fandoms(genres: Vec<String>, tags: Vec<String>, fandoms: Vec<String>) -> Self {
        let unit = |terms: Vec<String>| terms.into_iter().map(|term| (term, 1)).collect();
        Self::with_weighted_topics(unit(genres), unit(tags), unit(fandoms))
    }

    pub fn with_weighted_topics(
        genres: Vec<(String, u8)>,
        tags: Vec<(String, u8)>,
        fandoms: Vec<(String, u8)>,
    ) -> Self {
        Self {
            genres: WeightedTopics::new(genres),
            tags: WeightedTopics::new(tags),
            fandoms: WeightedTopics::new(fandoms),
        }
    }

    pub fn genres(&self) -> &[String] {
        &self.genres.terms
    }

    pub fn tags(&self) -> &[String] {
        &self.tags.terms
    }

    pub fn fandoms(&self) -> &[String] {
        &self.fandoms.terms
    }

    /// Per-dimension strongest topics, for a bounded indexed retrieval reserve.
    /// Empty when no signal exceeds the ordinary unit weight.
    pub fn strong_topics(&self) -> [Vec<String>; 3] {
        [
            self.genres.strong_terms(),
            self.tags.strong_terms(),
            self.fandoms.strong_terms(),
        ]
    }

    /// Maximum match per dimension, not the number of labels on a book.
    /// The sum is bounded by 3 * MAX_TOPIC_WEIGHT; zero means unknown.
    pub fn score(&self, genres: &[String], tags: &[String], fandoms: &[String]) -> u8 {
        self.genres.strongest(genres) + self.tags.strongest(tags) + self.fandoms.strongest(fandoms)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounds_and_deduplicates_interests() {
        let interests = ReaderInterests::new(
            (0..200).rev().map(|n| format!("{n:03}")).collect(),
            vec!["tag".into(), "".into(), "tag".into()],
        );
        assert_eq!(interests.genres().len(), MAX_INTEREST_TERMS);
        assert_eq!(interests.genres()[0], "000");
        assert!(interests.strong_topics().iter().all(Vec::is_empty));
        assert_eq!(interests.tags(), &["tag".to_owned()]);
    }

    #[test]
    fn weighted_topics_keep_strongest_and_do_not_reward_repeated_labels() {
        let mut genres = (0..200).map(|n| (format!("{n:03}"), 1)).collect::<Vec<_>>();
        genres.extend([("favorite".into(), 8), ("favorite".into(), 2)]);
        let interests = ReaderInterests::with_weighted_topics(
            genres,
            vec![("system".into(), 3), ("magic".into(), 5)],
            vec![("Marvel".into(), u8::MAX), ("ignored".into(), 0)],
        );
        assert_eq!(interests.genres().len(), MAX_INTEREST_TERMS);
        assert!(interests.genres().contains(&"favorite".to_owned()));
        assert_eq!(
            interests.score(
                &["favorite".into()],
                &["system".into(), "magic".into(), "magic".into()],
                &["Marvel".into()]
            ),
            21
        );
        assert_eq!(
            interests.strong_topics(),
            [
                vec!["favorite".to_owned()],
                vec!["magic".to_owned()],
                vec!["Marvel".to_owned()]
            ]
        );
        assert_eq!(interests.score(&[], &[], &["ignored".into()]), 0);
        assert_eq!(ReaderInterests::default().score(&[], &[], &[]), 0);
    }
}
