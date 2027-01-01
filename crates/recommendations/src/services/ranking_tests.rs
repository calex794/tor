use super::*;
fn seed_two() -> RankingSnapshot {
    let (s, st) = RankingSnapshot::empty(7)
        .unwrap()
        .start_verified_placement(20)
        .unwrap();
    assert_eq!(st, AnswerStatus::Ranked);
    let (s, st) = s.start_verified_placement(30).unwrap();
    assert_eq!(st, AnswerStatus::Placing);
    s
}
#[test]
fn first_book_seeds_without_question_and_second_is_canonical() {
    let s = seed_two();
    let q = s.next_question().unwrap().unwrap();
    assert_eq!((q.book_a_id, q.book_b_id), (20, 30));
    assert!(q.comparison_id.starts_with("book-compare-v1:"));
    assert_eq!(q.comparison_id, comparison_id(7, 20, 30, q.state_version));
}
#[test]
fn winning_and_losing_ranks_do_not_mutate_the_original_snapshot() {
    let s = seed_two();
    let q = s.next_question().unwrap().unwrap();
    let (ahead, status) = s
        .answer(q.state_version, &q.comparison_id, Outcome::BWins)
        .unwrap();
    assert_eq!(status, AnswerStatus::Ranked);
    assert_eq!(
        ahead
            .sorted_ranks()
            .iter()
            .map(|r| r.book_id)
            .collect::<Vec<_>>(),
        vec![30, 20]
    );
    assert_eq!(
        ahead
            .ranks
            .iter()
            .find(|r| r.book_id == 20)
            .unwrap()
            .comparisons_count,
        1
    );
    assert_eq!(s.ranks.len(), 1);
    let (behind, _) = s
        .answer(q.state_version, &q.comparison_id, Outcome::AWins)
        .unwrap();
    assert_eq!(
        behind
            .sorted_ranks()
            .iter()
            .map(|r| r.book_id)
            .collect::<Vec<_>>(),
        vec![20, 30]
    );
    assert_eq!(
        ahead
            .ranks
            .iter()
            .find(|r| r.book_id == 30)
            .unwrap()
            .confidence(),
        0.5
    );
}
#[test]
fn tie_group_preserves_shared_tier_and_deterministic_question() {
    let s = seed_two();
    let q = s.next_question().unwrap().unwrap();
    let (mut tied, status) = s
        .answer(q.state_version, &q.comparison_id, Outcome::Tie)
        .unwrap();
    assert_eq!(status, AnswerStatus::Ranked);
    assert_eq!(tied.ranks[0].tier, tied.ranks[1].tier);
    let (s, st) = tied.start_verified_placement(5).unwrap();
    tied = s;
    assert_eq!(st, AnswerStatus::Placing);
    let q = tied.next_question().unwrap().unwrap();
    assert_eq!(q.target_book_id, 20);
    assert_eq!(q.book_a_id, 20); // string BookReference order: "20" < "5".
}
#[test]
fn skip_is_sticky_until_explicit_resume_and_stale_answer_is_rejected() {
    let s = seed_two();
    let q = s.next_question().unwrap().unwrap();
    let (skipped, st) = s
        .answer(q.state_version, &q.comparison_id, Outcome::Skip)
        .unwrap();
    assert_eq!(st, AnswerStatus::Skipped);
    assert!(skipped.next_question().unwrap().is_none());
    assert_eq!(
        skipped.answer(q.state_version, &q.comparison_id, Outcome::AWins),
        Err(RankingError::Exhausted)
    );
    assert!(skipped
        .start_verified_placement(30)
        .unwrap()
        .0
        .next_question()
        .unwrap()
        .is_none());
    let resumed = skipped.resume_exhausted_skips().unwrap();
    let new_q = resumed.next_question().unwrap().unwrap();
    assert_ne!(new_q.comparison_id, q.comparison_id);
    assert_eq!(
        resumed.answer(q.state_version, &q.comparison_id, Outcome::AWins),
        Err(RankingError::Stale)
    );
}
#[test]
fn deferring_a_ranked_target_removes_it_without_fabricating_next_read() {
    let s = seed_two();
    let q = s.next_question().unwrap().unwrap();
    let (s, st) = s
        .answer(q.state_version, &q.comparison_id, Outcome::DeferA)
        .unwrap();
    assert_eq!(st, AnswerStatus::Deferred(20));
    assert!(s.ranks.is_empty());
    assert_eq!(s.start_verified_placement(20), Err(RankingError::Invalid));
    assert!(s
        .release_deferred_after_verified_read(20)
        .unwrap()
        .deferred_books
        .is_empty());
    assert!(s.placement.is_none());
}
#[test]
fn placement_requires_valid_distinct_ranks_and_single_active_candidate() {
    let s = seed_two();
    assert_eq!(s.start_verified_placement(40), Err(RankingError::Conflict));
    let mut broken = s.clone();
    broken.ranks.push(broken.ranks[0].clone());
    assert_eq!(broken.validate(), Err(RankingError::Invalid));
    assert_eq!(RankingSnapshot::empty(0), Err(RankingError::Invalid));
    assert_eq!(s.start_verified_placement(-1), Err(RankingError::Invalid));
}
#[test]
fn median_binary_placement_handles_multiple_existing_tiers() {
    let mut s = RankingSnapshot::empty(7).unwrap();
    for (id, tier) in [
        (1, -2 * TIER_STEP),
        (2, -TIER_STEP),
        (3, 0),
        (4, TIER_STEP),
        (5, 2 * TIER_STEP),
    ] {
        s.ranks.push(BookRank {
            book_id: id,
            tier,
            comparisons_count: 0,
        });
    }
    let (s, _) = s.start_verified_placement(9).unwrap();
    let q = s.next_question().unwrap().unwrap();
    assert_eq!(q.target_book_id, 3);
    let (s, st) = s
        .answer(q.state_version, &q.comparison_id, Outcome::BWins)
        .unwrap();
    assert_eq!(st, AnswerStatus::Placing);
    let q = s.next_question().unwrap().unwrap();
    assert_eq!(q.target_book_id, 1); // positions 0..1: midpoint 0
    let placement = s.placement.as_ref().unwrap();
    assert_eq!((placement.low_position, placement.high_position), (0, 1));
}
#[test]
fn extreme_tiers_insert_without_overflow_or_changing_order() {
    let mut ranks = vec![
        BookRank {
            book_id: 1,
            tier: i64::MIN,
            comparisons_count: 0,
        },
        BookRank {
            book_id: 2,
            tier: i64::MAX,
            comparisons_count: 0,
        },
    ];
    // Preserve floor-half of the positive gap, including opposite signs.
    assert_eq!(tier_for_insert(&mut ranks, 1), Ok(-1));
    assert_eq!(ranks[0].tier, i64::MIN);
    assert_eq!(ranks[1].tier, i64::MAX);

    let left = tier_for_insert(&mut ranks, 0).unwrap();
    assert!(left < ranks[0].tier && ranks[0].tier < ranks[1].tier);
    ranks[1].tier = i64::MAX;
    let right = tier_for_insert(&mut ranks, 2).unwrap();
    assert!(ranks[0].tier < ranks[1].tier && ranks[1].tier < right);
}

#[test]
fn placement_rejects_extreme_signed_positions() {
    let mut state = seed_two();
    state.placement.as_mut().unwrap().high_position = i32::MAX;
    assert_eq!(state.next_question(), Err(RankingError::Invalid));
    state.placement.as_mut().unwrap().high_position = 0;
    state.placement.as_mut().unwrap().low_position = i32::MIN;
    assert_eq!(state.next_question(), Err(RankingError::Invalid));
}

#[test]
fn sparse_tiers_rebalance_without_losing_ties() {
    let mut ranks = vec![
        BookRank {
            book_id: 1,
            tier: 0,
            comparisons_count: 0,
        },
        BookRank {
            book_id: 2,
            tier: 1,
            comparisons_count: 0,
        },
        BookRank {
            book_id: 3,
            tier: 1,
            comparisons_count: 0,
        },
    ];
    let new_tier = tier_for_insert(&mut ranks, 1).unwrap();
    assert!(ranks[0].tier < new_tier && new_tier < ranks[1].tier);
    assert_eq!(ranks[1].tier, ranks[2].tier);
}
#[test]
fn ranking_is_strictly_personal_no_global_book_popularity() {
    let s = seed_two();
    let mut other = s.clone();
    other.user_id = 8;
    let first = s.next_question().unwrap().unwrap();
    let second = other.next_question().unwrap().unwrap();
    assert_ne!(first.comparison_id, second.comparison_id);
    assert_eq!(
        other.answer(first.state_version, &first.comparison_id, Outcome::AWins),
        Err(RankingError::Stale)
    );
}

#[test]
fn midpoint_iterator_matches_old_sorted_order_for_all_small_windows() {
    for low in 0..40 {
        for high in low..50 {
            let mid = i32::midpoint(low, high);
            let mut expected = (low..=high).collect::<Vec<_>>();
            expected.sort_by_key(|n| ((i64::from(*n) - i64::from(mid)).abs(), *n));
            assert_eq!(
                positions_near_midpoint(low, high).collect::<Vec<_>>(),
                expected
            );
        }
    }
}

// Independent reference for the old question-selection algorithm. The
// string pair identity, tied-tier member order and skip order are observable.
fn legacy_candidates(state: &RankingSnapshot) -> Vec<(i64, i32)> {
    let placement = state.placement.as_ref().unwrap();
    let mut groups = BTreeMap::<i64, Vec<i64>>::new();
    for rank in &state.ranks {
        groups.entry(rank.tier).or_default().push(rank.book_id);
    }
    let mut groups: Vec<_> = groups.into_values().collect();
    for ids in &mut groups {
        ids.sort_by_key(ToString::to_string);
    }
    let mid = i32::midpoint(placement.low_position, placement.high_position);
    let mut positions: Vec<_> = (placement.low_position..=placement.high_position).collect();
    positions.sort_by_key(|n| ((i64::from(*n) - i64::from(mid)).abs(), *n));
    let mut result = Vec::new();
    for position in positions {
        for &id in &groups[position as usize] {
            result.push((id, position));
        }
    }
    result
}

#[test]
fn cached_keys_and_lazy_positions_preserve_questions_and_skips() {
    let mut state = RankingSnapshot::empty(17).unwrap();
    // Lexicographic IDs (not numeric), multiple ties, extreme tier values.
    for (book_id, tier) in [
        (2, i64::MIN),
        (100, 0),
        (10, 0),
        (1, 0),
        (i64::MAX, 1),
        (20, 1),
        (3, i64::MAX),
    ] {
        state.ranks.push(BookRank {
            book_id,
            tier,
            comparisons_count: 0,
        });
    }
    let (state, _) = state.start_verified_placement(5).unwrap();
    let mut expected = state.ranks.clone();
    expected.sort_by(|a, b| {
        a.tier
            .cmp(&b.tier)
            .then_with(|| a.book_id.to_string().cmp(&b.book_id.to_string()))
    });
    assert_eq!(state.sorted_ranks(), expected);
    for low in 0..4 {
        for high in low..4 {
            let mut state = state.clone();
            let placement = state.placement.as_mut().unwrap();
            placement.low_position = low;
            placement.high_position = high;
            for (id, position) in legacy_candidates(&state) {
                let question = state.next_question().unwrap().unwrap();
                let (a, b) = if id.to_string() < 5_i64.to_string() {
                    (id, 5)
                } else {
                    (5, id)
                };
                assert_eq!(
                    question,
                    Question {
                        comparison_id: comparison_id(17, a, b, question.state_version),
                        book_a_id: a,
                        book_b_id: b,
                        placing_book_id: 5,
                        target_book_id: id,
                        state_version: state.placement.as_ref().unwrap().state_version,
                    }
                );
                let (selected, actual_position) = state
                    .next_question_validated(state.placement.as_ref().unwrap())
                    .unwrap()
                    .unwrap();
                assert_eq!((selected, actual_position), (question.clone(), position));
                let (next, status) = state
                    .answer(
                        question.state_version,
                        &question.comparison_id,
                        Outcome::Skip,
                    )
                    .unwrap();
                assert_eq!(status, AnswerStatus::Skipped);
                state = next;
            }
            assert!(state.next_question().unwrap().is_none());
        }
    }
}

#[test]
fn full_rank_cap_exhaustion_preserves_all_tied_member_order() {
    let mut state = RankingSnapshot::empty(7).unwrap();
    for id in (1..=499).rev() {
        state.ranks.push(BookRank {
            book_id: id,
            tier: id % 17,
            comparisons_count: 0,
        });
    }
    let (mut state, _) = state.start_verified_placement(500).unwrap();
    for (id, _) in legacy_candidates(&state) {
        let question = state.next_question().unwrap().unwrap();
        assert_eq!(question.target_book_id, id);
        // Existing validated comparison identity; no question or rank is
        // manufactured for a skipped pair.
        state
            .skipped_pairs
            .insert((question.book_a_id, question.book_b_id));
    }
    assert!(state.next_question().unwrap().is_none());
    let resumed = state.resume_exhausted_skips().unwrap();
    assert!(resumed.next_question().unwrap().is_some());
}

#[test]
fn rebalance_retains_tier_order_and_ties_at_every_insertion_position() {
    let original = vec![
        BookRank {
            book_id: 10,
            tier: i64::MIN,
            comparisons_count: 1,
        },
        BookRank {
            book_id: 2,
            tier: i64::MIN + 1,
            comparisons_count: 2,
        },
        BookRank {
            book_id: 100,
            tier: i64::MIN + 1,
            comparisons_count: 3,
        },
        BookRank {
            book_id: 7,
            tier: i64::MAX,
            comparisons_count: 4,
        },
    ];
    for position in 0..=3 {
        let mut ranks = original.clone();
        let tier = tier_for_insert(&mut ranks, position).unwrap();
        let tiers = distinct_tiers(&ranks);
        assert_eq!(tiers.len(), 3);
        assert!(position == 0 || tiers[position - 1] < tier);
        assert!(position == tiers.len() || tier < tiers[position]);
        assert_eq!(ranks[1].tier, ranks[2].tier);
        assert_eq!(
            ranks
                .iter()
                .map(|rank| (rank.book_id, rank.comparisons_count))
                .collect::<Vec<_>>(),
            original
                .iter()
                .map(|rank| (rank.book_id, rank.comparisons_count))
                .collect::<Vec<_>>()
        );
    }
}
