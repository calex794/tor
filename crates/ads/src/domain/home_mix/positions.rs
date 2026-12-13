//! HOME-05E1: source separation for the mixed homepage only.
//! Selection keeps the existing exact owner-cap feasibility and relevance.
//! The final stable merge enforces hard promotional spacing without new draws.
use super::{allocate_scored_with_personalization, Allocation, Candidate, MixError, Source};
use crate::domain::home_policy::HomePolicy;
use std::collections::VecDeque;

pub(crate) fn allocate_home_scored(
    candidates: &[Candidate],
    scores: &[u8],
    seed: i64,
) -> Result<Allocation, MixError> {
    allocate_home_configured(candidates, scores, seed, HomePolicy::default())
}

pub(crate) fn allocate_home_configured(
    candidates: &[Candidate],
    scores: &[u8],
    seed: i64,
    config: HomePolicy,
) -> Result<Allocation, MixError> {
    let organic = candidates
        .iter()
        .filter(|card| card.source == Source::Organic && card.weight > 0)
        .count();
    let policy = config.allocation_policy(u32::try_from(organic).map_err(|_| MixError::Limit)?);
    let mut result = allocate_scored_with_personalization(
        candidates,
        scores,
        policy,
        seed,
        config.personalization_percent(),
    )?;
    result.indices = separate_promotions(candidates, &result.indices)?;
    result.spacing_relaxations = result
        .indices
        .iter()
        .enumerate()
        .filter(|&(position, &index)| {
            result.indices[..position]
                .iter()
                .rev()
                .take(policy.owner_gap as usize)
                .any(|&prior| candidates[prior].owner_user_id == candidates[index].owner_user_id)
        })
        .count()
        .try_into()
        .map_err(|_| MixError::Limit)?;
    Ok(result)
}

fn separate_promotions(
    candidates: &[Candidate],
    selected: &[usize],
) -> Result<Vec<usize>, MixError> {
    let mut organic = VecDeque::new();
    let mut promoted = VecDeque::new();
    for (position, &index) in selected.iter().enumerate() {
        let candidate = candidates.get(index).ok_or(MixError::InvalidIdentity)?;
        if candidate.source == Source::Organic {
            organic.push_back((position, index));
        } else {
            promoted.push_back((position, index));
        }
    }
    if promoted.len() > organic.len().saturating_add(1) {
        return Err(MixError::Infeasible);
    }
    let mut result = Vec::with_capacity(selected.len());
    let mut previous_promoted = false;
    while !organic.is_empty() || !promoted.is_empty() {
        let choose_promotion = match (organic.front(), promoted.front()) {
            (_, None) => false,
            (None, Some(_)) => true,
            (Some(o), Some(p)) => {
                !previous_promoted && (promoted.len() > organic.len() || p.0 < o.0)
            }
        };
        if choose_promotion && previous_promoted {
            return Err(MixError::Infeasible);
        }
        let (_, index) = if choose_promotion {
            promoted.pop_front()
        } else {
            organic.pop_front()
        }
        .ok_or(MixError::Infeasible)?;
        result.push(index);
        previous_promoted = choose_promotion;
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn item(index: usize, source: Source) -> Candidate {
        Candidate {
            book_id: i64::try_from(index + 1).unwrap(),
            owner_user_id: Some(i64::try_from(index % 5 + 1).unwrap()),
            source,
            weight: if source == Source::Organic {
                1
            } else {
                u32::MAX
            },
        }
    }

    #[test]
    fn stable_separation_exhausts_all_small_source_patterns() {
        for size in 0..=10 {
            for mask in 0..(1_usize << size) {
                let candidates = (0..size)
                    .map(|index| {
                        item(
                            index,
                            if mask & (1 << index) == 0 {
                                Source::Organic
                            } else {
                                Source::Editorial
                            },
                        )
                    })
                    .collect::<Vec<_>>();
                let order = (0..size).collect::<Vec<_>>();
                let promotions = mask.count_ones() as usize;
                if promotions > size - promotions + 1 {
                    assert_eq!(
                        separate_promotions(&candidates, &order),
                        Err(MixError::Infeasible)
                    );
                    continue;
                }
                let output = separate_promotions(&candidates, &order).unwrap();
                assert_eq!(
                    output.iter().copied().collect::<BTreeSet<_>>(),
                    order.iter().copied().collect()
                );
                assert!(output.windows(2).all(|pair| {
                    candidates[pair[0]].source == Source::Organic
                        || candidates[pair[1]].source == Source::Organic
                }));
                for source in [Source::Organic, Source::Editorial] {
                    let filter = |index: &&usize| candidates[**index].source == source;
                    assert_eq!(
                        output.iter().filter(filter).collect::<Vec<_>>(),
                        order.iter().filter(filter).collect::<Vec<_>>()
                    );
                }
            }
        }
    }

    #[test]
    fn mixed_inventory_never_relaxes_promotion_ceiling_or_spacing() {
        for organic in [0, 1, 2, 8, 39, 80] {
            let candidates = (0..organic + 40)
                .map(|index| {
                    item(
                        index,
                        if index < organic {
                            Source::Organic
                        } else if index == organic {
                            Source::Paid
                        } else {
                            Source::Editorial
                        },
                    )
                })
                .collect::<Vec<_>>();
            let scores = vec![24; candidates.len()];
            for seed in 0..8 {
                let result = allocate_home_scored(&candidates, &scores, seed).unwrap();
                let sources = result
                    .indices
                    .iter()
                    .map(|&index| candidates[index].source)
                    .collect::<Vec<_>>();
                let promo = sources
                    .iter()
                    .filter(|&&source| source == Source::Editorial)
                    .count();
                assert_eq!(sources.len(), (organic + 10.min(organic + 1)).min(40));
                assert!(promo <= 10 && !sources.contains(&Source::Paid));
                assert!(sources
                    .windows(2)
                    .all(|pair| pair.contains(&Source::Organic)));
            }
        }
    }

    #[test]
    fn configured_personalization_preserves_default_and_exact_twenty_draw_share() {
        for draw in 0..40 {
            assert_eq!(super::super::personalized_draw(draw, 80), draw % 5 != 4);
        }
        for percent in (0..=100).step_by(5) {
            let count = (0..20)
                .filter(|&draw| super::super::personalized_draw(draw, percent))
                .count();
            assert_eq!(count, (percent / 5) as usize);
        }
    }

    #[test]
    fn configured_row_keeps_source_caps_and_spacing_for_short_and_full_inventory() {
        for slots in [10_u32, 11, 20, 40] {
            for organic in [0, 1, 4, 15, 50] {
                let cap = slots.div_ceil(2).min(10);
                let config = HomePolicy::new(slots, cap, 0, 30, slots - cap).unwrap();
                let candidates = (0..organic + 20)
                    .map(|index| {
                        item(
                            index,
                            if index < organic {
                                Source::Organic
                            } else if index == organic {
                                Source::Paid
                            } else {
                                Source::Editorial
                            },
                        )
                    })
                    .collect::<Vec<_>>();
                let result = allocate_home_configured(
                    &candidates,
                    &vec![24; candidates.len()],
                    1,
                    config,
                )
                .unwrap();
                let sources = result
                    .indices
                    .iter()
                    .map(|&index| candidates[index].source)
                    .collect::<Vec<_>>();
                let promotions = sources
                    .iter()
                    .filter(|&&source| source == Source::Editorial)
                    .count();
                assert!(sources.len() <= slots as usize);
                assert!(promotions <= cap as usize);
                assert!(!sources.contains(&Source::Paid));
                assert!(sources
                    .windows(2)
                    .all(|pair| pair.contains(&Source::Organic)));
            }
        }
    }

}
