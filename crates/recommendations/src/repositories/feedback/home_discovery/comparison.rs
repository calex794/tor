//! Administrator-only comparison on the current reader's own eligible shelf.
//! This method is never called on the serving path.
use super::{FeedbackError, HomeDiscoverySnapshot, PgRecommendations};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug)]
pub struct ReturnSample {
    pub returned: i64,
    pub eligible: i64,
}

impl ReturnSample {
    fn usable(self) -> bool {
        self.eligible >= 20 && (0..=self.eligible).contains(&self.returned)
    }

    // At least 10 percentage points, without rounding or a float tie.
    // Each positive BIGINT product fits into a signed 128-bit integer.
    fn higher_than(self, other: Self) -> bool {
        if !self.usable() || !other.usable() {
            return false;
        }
        let a = i128::from(self.eligible);
        let b = i128::from(other.eligible);
        i128::from(self.returned) * b - i128::from(other.returned) * a >= (a * b + 9) / 10
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Comparison {
    pub book_id: i64,
    pub baseline: usize,
    pub shadow: usize,
}

type Signals = BTreeMap<i64, [Option<ReturnSample>; 2]>;

impl PgRecommendations {
    /// Compare only within the live, eligible top 12. Do not fetch any
    /// additional book, score a guest or expose a reader's interests.
    pub async fn compare_discovery(
        &self,
        actor: i64,
        digest: &[u8; 32],
        snapshot: &HomeDiscoverySnapshot,
        signals: &Signals,
    ) -> Result<Vec<Comparison>, FeedbackError> {
        let ranked = self.ranked_discovery(actor, digest, snapshot, true).await?;
        let order: Vec<_> = ranked
            .into_iter()
            .map(|(score, card)| (score, card.book_id))
            .collect();
        Ok(compare(&order, signals))
    }
}

fn compare(order: &[(u8, i64)], signals: &Signals) -> Vec<Comparison> {
    let mut result: Vec<_> = order
        .iter()
        .enumerate()
        .map(|(i, &(_, book_id))| Comparison {
            book_id,
            baseline: i + 1,
            shadow: i + 1,
        })
        .collect();
    let mut i = 1;
    while i < order.len() {
        let (left_score, left) = order[i - 1];
        let (right_score, right) = order[i];
        if left_score == right_score
            && let Some([Some(l7), Some(l30)]) = signals.get(&left)
            && let Some([Some(r7), Some(r30)]) = signals.get(&right)
            && r7.higher_than(*l7)
            && r30.higher_than(*l30)
        {
            // Disjoint adjacent swaps only. Keep the rotating exploration
            // slots, the accepted interest tiers and all sparse entries.
            result[i - 1].shadow = i + 1;
            result[i].shadow = i;
            i += 1;
        }
        i += 1;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn both(returned: i64, eligible: i64) -> [Option<ReturnSample>; 2] {
        [Some(ReturnSample { returned, eligible }); 2]
    }

    #[test]
    fn only_adjacent_ties_with_two_mature_samples_can_move() {
        let order = [(3, 10), (3, 11), (3, 12), (2, 13), (2, 14)];
        let mut signals = Signals::new();
        let base = compare(&order, &signals);
        assert!(base.iter().all(|r| r.baseline == r.shadow));
        signals.insert(10, both(2, 20));
        signals.insert(11, both(8, 40));
        signals.insert(12, both(14, 20));
        signals.insert(13, both(20, 20));
        let result = compare(&order, &signals);
        assert_eq!(result, compare(&order, &signals));
        assert_eq!(
            result.iter().map(|r| r.shadow).collect::<Vec<_>>(),
            [2, 1, 3, 4, 5]
        );
        assert_eq!(result[0].book_id, 10);
        assert_eq!(result[1].book_id, 11);
        assert_eq!(result[4].book_id, 14);
    }

    #[test]
    fn sparse_one_sided_invalid_or_close_signals_preserve_the_rotation() {
        let order = [(3, 10), (3, 11)];
        let mut signals = Signals::from([(10, both(0, 20))]);
        let base = compare(&order, &signals);
        for sample in [
            both(19, 19),
            both(21, 20),
            both(1, 20),
            both(-1, 20),
            [both(20, 20)[0], None],
            [both(20, 20)[0], both(0, 20)[1]],
        ] {
            signals.insert(11, sample);
            assert_eq!(base, compare(&order, &signals));
        }
        assert!(both(i64::MAX, i64::MAX)[0]
            .unwrap()
            .higher_than(both(0, 20)[0].unwrap()));
    }
}
