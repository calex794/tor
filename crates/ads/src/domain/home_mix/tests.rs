use super::*;
use std::collections::{BTreeMap, HashSet};

fn candidate(id: i64, owner: Option<i64>, source: Source, weight: u32) -> Candidate {
    Candidate {
        book_id: id,
        owner_user_id: owner,
        source,
        weight,
    }
}

fn policy(slots: u32, paid: u32, editorial: u32, percent: u32) -> Policy {
    Policy {
        slots,
        paid_limit: paid,
        editorial_limit: editorial,
        owner_percent: percent,
        owner_gap: 2,
    }
}

fn owner_counts(candidates: &[Candidate], indices: &[usize]) -> BTreeMap<Option<i64>, u32> {
    let mut counts = BTreeMap::new();
    for &index in indices {
        *counts.entry(candidates[index].owner_user_id).or_default() += 1;
    }
    counts
}

#[test]
fn three_sources_have_hard_ceilings_and_organic_can_fill_unclaimed_slots() {
    let candidates = (1..=120)
        .map(|id| {
            let source = match id % 3 {
                0 => Source::Paid,
                1 => Source::Editorial,
                _ => Source::Organic,
            };
            candidate(id, Some(id % 5 + 1), source, 1)
        })
        .collect::<Vec<_>>();
    for seed in 0..32 {
        let result = allocate(&candidates, policy(40, 0, 10, 30), seed).unwrap();
        assert_eq!(result.indices.len(), 40);
        assert_eq!(result.requested_owner_cap, 12);
        assert_eq!(result.effective_owner_cap, 12);
        assert_eq!(result.indices.iter().collect::<HashSet<_>>().len(), 40);
        let mut counts = [0; 3];
        for &index in &result.indices {
            counts[candidates[index].source.index()] += 1;
        }
        assert_eq!(counts[0], 0);
        assert!(counts[1] <= 10);
        assert!(counts[2] >= 30);
        assert!(owner_counts(&candidates, &result.indices)
            .values()
            .all(|&count| count <= 12));
        let paid_enabled = allocate(&candidates, policy(40, 10, 10, 30), seed).unwrap();
        let mut counts = [0; 3];
        for &index in &paid_enabled.indices {
            counts[candidates[index].source.index()] += 1;
        }
        assert!(counts[0] <= 10 && counts[1] <= 10 && counts[2] >= 20);
        assert_eq!(paid_enabled.indices.len(), 40);
    }
}

#[test]
fn lookahead_preserves_a_feasible_owner_cap_even_against_huge_weights() {
    let candidates = [
        candidate(1, Some(1), Source::Editorial, u32::MAX),
        candidate(2, Some(1), Source::Editorial, u32::MAX),
        candidate(3, Some(1), Source::Organic, 1),
        candidate(4, Some(1), Source::Organic, 1),
        candidate(5, Some(2), Source::Editorial, 1),
        candidate(6, Some(2), Source::Editorial, 1),
    ];
    let result = allocate(&candidates, policy(4, 0, 2, 50), 17).unwrap();
    assert_eq!(result.requested_owner_cap, 2);
    assert_eq!(result.effective_owner_cap, 2);
    assert_eq!(
        result.indices.into_iter().collect::<HashSet<_>>(),
        HashSet::from([2, 3, 4, 5])
    );
}

#[test]
fn unknown_owner_cap_relaxes_only_as_far_as_needed() {
    let candidates = (1..=42)
        .map(|id| candidate(id, None, Source::Organic, 1))
        .collect::<Vec<_>>();
    let result = allocate(&candidates, policy(40, 0, 0, 30), 2).unwrap();
    assert_eq!(result.indices.len(), 40);
    assert_eq!(result.requested_owner_cap, 12);
    assert_eq!(result.effective_owner_cap, 40);
    assert_eq!(result.spacing_relaxations, 39);
}

#[test]
fn spacing_uses_other_owners_when_feasible_and_order_is_reproducible() {
    let candidates = (1..=24)
        .map(|id| candidate(id, Some(id % 3 + 1), Source::Organic, 1))
        .collect::<Vec<_>>();
    let result = allocate(&candidates, policy(12, 0, 0, 34), 83).unwrap();
    assert_eq!(result.indices.len(), 12);
    assert_eq!(result.spacing_relaxations, 0);
    let owners = result
        .indices
        .iter()
        .map(|&index| candidates[index].owner_user_id)
        .collect::<Vec<_>>();
    assert!(owners.windows(3).all(|window| {
        window[0] != window[1] && window[0] != window[2] && window[1] != window[2]
    }));
    let ids = result
        .indices
        .iter()
        .map(|&index| candidates[index].book_id)
        .collect::<Vec<_>>();
    let mut reversed = candidates;
    reversed.reverse();
    let result = allocate(&reversed, policy(12, 0, 0, 34), 83).unwrap();
    assert_eq!(
        result
            .indices
            .iter()
            .map(|&index| reversed[index].book_id)
            .collect::<Vec<_>>(),
        ids
    );
}

// Independent oracle: enumerate every subset, maximize cardinality under
// hard ceilings, then minimize the largest owner count for that cardinality.
fn brute_force(candidates: &[Candidate], policy: Policy) -> (u32, u32) {
    let mut best = (0, 0);
    for mask in 0..(1_usize << candidates.len()) {
        let selected = (0..candidates.len())
            .filter(|&index| mask & (1 << index) != 0)
            .collect::<Vec<_>>();
        let len = selected.len() as u32;
        let mut counts = [0_u32; 3];
        for &index in &selected {
            counts[candidates[index].source.index()] += 1;
        }
        if len > policy.slots || counts[0] > policy.paid_limit || counts[1] > policy.editorial_limit
        {
            continue;
        }
        let cap = owner_counts(candidates, &selected)
            .into_values()
            .max()
            .unwrap_or(0);
        if len > best.0 || (len == best.0 && cap < best.1) {
            best = (len, cap);
        }
    }
    best
}

#[test]
fn bounded_allocator_matches_exhaustive_subset_oracle() {
    let universe = [
        candidate(1, Some(1), Source::Paid, 99),
        candidate(2, Some(1), Source::Editorial, 1),
        candidate(3, Some(1), Source::Organic, 42),
        candidate(4, Some(2), Source::Paid, 1),
        candidate(5, Some(2), Source::Editorial, 5),
        candidate(6, None, Source::Organic, 7),
    ];
    for mask in 0..64 {
        let candidates = universe
            .iter()
            .enumerate()
            .filter(|(index, _)| mask & (1 << index) != 0)
            .map(|(_, &c)| c)
            .collect::<Vec<_>>();
        for paid in 0..=2 {
            for editorial in 0..=2 {
                let policy = policy(4, paid, editorial, 30);
                let (len, minimum_cap) = brute_force(&candidates, policy);
                let result = allocate(&candidates, policy, i64::from(mask)).unwrap();
                assert_eq!(result.indices.len() as u32, len);
                assert_eq!(
                    result.effective_owner_cap,
                    result.requested_owner_cap.max(minimum_cap)
                );
                assert!(owner_counts(&candidates, &result.indices)
                    .values()
                    .all(|&count| count <= result.effective_owner_cap));
            }
        }
    }
}

#[test]
fn invalid_inputs_fail_and_zero_weight_does_not_consume_a_slot() {
    let policy = policy(4, 0, 1, 30);
    let first = candidate(1, Some(1), Source::Organic, 1);
    let second = candidate(1, Some(1), Source::Editorial, 1);
    assert_eq!(
        allocate(&[first, second], policy, 0),
        Err(MixError::DuplicateBook)
    );
    assert_eq!(
        allocate(&[candidate(2, Some(0), Source::Organic, 1)], policy, 0),
        Err(MixError::InvalidIdentity)
    );
    assert_eq!(
        allocate(
            &[first],
            Policy {
                owner_percent: 0,
                ..policy
            },
            0
        ),
        Err(MixError::InvalidPolicy)
    );
    assert!(
        allocate(&[candidate(2, None, Source::Organic, 0)], policy, 0)
            .unwrap()
            .indices
            .is_empty()
    );
}

#[test]
fn matching_interests_precede_unrelated_high_weights_without_breaking_caps() {
    let candidates = (1..=160)
        .map(|id| {
            let source = if id <= 40 {
                Source::Editorial
            } else {
                Source::Organic
            };
            candidate(
                id,
                Some(id % 5 + 1),
                source,
                if id % 2 == 0 { 1 } else { 1000 },
            )
        })
        .collect::<Vec<_>>();
    let relevant = candidates
        .iter()
        .map(|c| c.book_id % 2 == 0)
        .collect::<Vec<_>>();
    let policy = policy(40, 0, 10, 30);
    for seed in 0..32 {
        let result = allocate_relevant(&candidates, &relevant, policy, seed).unwrap();
        assert_eq!(result.indices.len(), 40);
        assert!(result.indices.iter().filter(|&&i| relevant[i]).count() >= 32);
        assert!(result.indices.iter().take(4).all(|&i| relevant[i]));
        assert!(owner_counts(&candidates, &result.indices)
            .values()
            .all(|&n| n <= 12));
        assert!(
            result
                .indices
                .iter()
                .filter(|&&i| candidates[i].source == Source::Editorial)
                .count()
                <= 10
        );
        let empty = vec![false; candidates.len()];
        assert_eq!(
            allocate_relevant(&candidates, &empty, policy, seed).unwrap(),
            allocate(&candidates, policy, seed).unwrap()
        );
    }
    assert_eq!(
        allocate_relevant(&candidates, &[], policy, 0),
        Err(MixError::Limit)
    );
}

#[test]
fn stronger_interest_wins_personal_draws_even_against_maximum_campaign_weight() {
    let candidates = [
        candidate(1, Some(1), Source::Organic, 1),
        candidate(2, Some(2), Source::Organic, 1),
        candidate(3, Some(3), Source::Organic, 1),
        candidate(4, Some(4), Source::Organic, 1),
        candidate(5, Some(5), Source::Organic, 1),
        candidate(6, Some(6), Source::Editorial, u32::MAX),
    ];
    let scores = [8, 8, 8, 8, 8, 1];
    let policy = policy(5, 0, 1, 100);
    let mut explored = false;
    for seed in 0..32 {
        let result = allocate_scored(&candidates, &scores, policy, seed).unwrap();
        assert_eq!(result.indices.len(), 5);
        assert!(result.indices.iter().take(4).all(|&i| scores[i] == 8));
        explored |= scores[result.indices[4]] == 1;
    }
    assert!(explored, "the fifth draw must still permit exploration");
    assert_eq!(
        allocate_scored(&candidates, &[], policy, 0),
        Err(MixError::Limit)
    );
}
mod full_pool;
