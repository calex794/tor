//! HOME-02: deterministic weighted sampling without replacement from an
//! already authorized, deduplicated and bounded candidate pool. No reader ID,
//! money, storage, clock or tracking belongs to the allocation function.
use sha2::{Digest, Sha256};

pub const MAX_CANDIDATES: usize = 512;
pub const MAX_SLOTS: u32 = 40;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WeightedCandidate {
    pub book_id: i64,
    pub weight: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AllocationError {
    Limit,
    InvalidBook,
    DuplicateBook,
}

/// Returns indices into the input, in selected display order. A zero weight
/// excludes that candidate. Equal inputs and seed produce identical book IDs
/// regardless of input ordering. Weighted probabilities apply to each draw
/// among the remaining candidates, not to observed impressions.
pub fn weighted_order(
    candidates: &[WeightedCandidate],
    slots: u32,
    seed: i64,
) -> Result<Vec<usize>, AllocationError> {
    if candidates.len() > MAX_CANDIDATES || slots > MAX_SLOTS {
        return Err(AllocationError::Limit);
    }
    if candidates.iter().any(|candidate| candidate.book_id <= 0) {
        return Err(AllocationError::InvalidBook);
    }
    let mut remaining = (0..candidates.len()).collect::<Vec<_>>();
    remaining.sort_unstable_by_key(|&index| candidates[index].book_id);
    if remaining
        .windows(2)
        .any(|pair| candidates[pair[0]].book_id == candidates[pair[1]].book_id)
    {
        return Err(AllocationError::DuplicateBook);
    }
    remaining.retain(|&index| candidates[index].weight > 0);
    let mut selected = Vec::new();
    let mut total: u64 = remaining
        .iter()
        .map(|&index| u64::from(candidates[index].weight))
        .sum();
    for draw in 0..slots {
        if total == 0 {
            break;
        }
        let mut ticket = draw_ticket(seed, draw, total);
        let position = remaining
            .iter()
            .position(|&index| {
                let weight = u64::from(candidates[index].weight);
                if ticket < weight {
                    true
                } else {
                    ticket -= weight;
                    false
                }
            })
            .expect("ticket is below the positive total weight");
        let index = remaining.remove(position);
        total -= u64::from(candidates[index].weight);
        selected.push(index);
    }
    Ok(selected)
}

pub(super) fn draw_ticket(seed: i64, draw: u32, total: u64) -> u64 {
    let mut hasher = Sha256::new();
    hasher.update(b"TOR-HOME-WEIGHTED-V1");
    hasher.update(seed.to_be_bytes());
    hasher.update(draw.to_be_bytes());
    let digest = hasher.finalize();
    let sample = u64::from_be_bytes(digest[..8].try_into().expect("SHA256 prefix"));
    // The high half of the 128-bit product maps a 64-bit sample to [0,total).
    // No float, overflow, unbounded rejection loop or reader-specific state.
    u64::try_from((u128::from(sample) * u128::from(total)) >> 64).expect("high half fits")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn candidate(book_id: i64, weight: u32) -> WeightedCandidate {
        WeightedCandidate { book_id, weight }
    }

    fn ids(candidates: &[WeightedCandidate], slots: u32, seed: i64) -> Vec<i64> {
        weighted_order(candidates, slots, seed)
            .unwrap()
            .into_iter()
            .map(|index| candidates[index].book_id)
            .collect()
    }

    #[test]
    fn stable_permutation_excludes_zero_and_never_repeats() {
        let input = [
            candidate(4, 25),
            candidate(1, 100),
            candidate(3, 0),
            candidate(2, 75),
        ];
        let mut reversed = input;
        reversed.reverse();
        let selected = ids(&input, 40, 100);
        assert_eq!(selected, ids(&input, 40, 100));
        assert_eq!(selected, ids(&reversed, 40, 100));
        assert_eq!(
            selected.into_iter().collect::<HashSet<_>>(),
            HashSet::from([1, 2, 4])
        );
        assert!(ids(&input, 0, 100).is_empty());
        assert!(ids(&[], 40, 100).is_empty());
    }

    #[test]
    fn first_position_follows_relative_weights_across_10000_seeds() {
        let candidates = [
            candidate(1, 100),
            candidate(2, 75),
            candidate(3, 50),
            candidate(4, 25),
        ];
        let mut counts = [0; 4];
        for seed in 0..10_000 {
            let index = weighted_order(&candidates, 1, seed).unwrap()[0];
            counts[index] += 1;
        }
        for (actual, expected) in counts.into_iter().zip([4000_i32, 3000, 2000, 1000]) {
            assert!((actual - expected).abs() <= 200, "{counts:?}");
        }
    }

    #[test]
    fn low_weight_books_are_not_permanently_excluded_by_a_high_weight() {
        let candidates = (1..=60)
            .map(|id| candidate(id, if id == 1 { 100 } else { 1 }))
            .collect::<Vec<_>>();
        let mut seen = HashSet::new();
        for seed in 0..128 {
            let selected = ids(&candidates, 40, seed);
            assert_eq!(selected.len(), 40);
            assert_eq!(selected.iter().collect::<HashSet<_>>().len(), 40);
            seen.extend(selected);
        }
        assert_eq!(seen.len(), 60);
    }

    #[test]
    fn invalid_or_unbounded_inputs_fail_closed_and_extreme_weights_fit() {
        assert_eq!(
            weighted_order(&[candidate(0, 1)], 1, 0),
            Err(AllocationError::InvalidBook)
        );
        assert_eq!(
            weighted_order(&[candidate(1, 1), candidate(1, 0)], 2, 0),
            Err(AllocationError::DuplicateBook)
        );
        assert_eq!(
            weighted_order(&[], MAX_SLOTS + 1, 0),
            Err(AllocationError::Limit)
        );
        let mut largest = (1..=512)
            .map(|id| candidate(id, u32::MAX))
            .collect::<Vec<_>>();
        assert_eq!(ids(&largest, MAX_SLOTS, i64::MAX).len(), 40);
        largest.push(candidate(513, 1));
        assert_eq!(
            weighted_order(&largest, MAX_SLOTS, 0),
            Err(AllocationError::Limit)
        );
    }
}
