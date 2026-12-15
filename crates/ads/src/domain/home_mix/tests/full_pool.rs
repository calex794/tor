//! Production A4 allocation on full candidate pools, independent of SQL row order.
use super::super::{allocate, Candidate, Policy, Source};
use crate::domain::home_pacing::{CampaignTarget, Evidence, PacingSnapshot};
use std::collections::{BTreeMap, BTreeSet};

const UNTIL: i64 = 1_800_000_000;
const NOW: i64 = UNTIL + 1_000;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Entry {
    candidate: Candidate,
    // Preserve the full campaign receipt associated with each selected index.
    receipt: Option<(i64, i64)>,
}

fn pool(profile: u32, pacing: Option<&PacingSnapshot>, now: i64) -> Vec<Entry> {
    (1..=512_i64)
        .map(|id| {
            let owner = match profile {
                0 => Some(id % 16 + 1),
                1 => None,
                2 if id <= 480 => Some(1),
                2 => Some(id),
                _ => Some(id),
            };
            let (source, weight, receipt) = if id <= 256 {
                let base = (id % 101 + 1) as u32;
                let live = CampaignTarget {
                    campaign_id: 1_000 + id,
                    book_id: id,
                    revision: if id % 7 == 0 { 4 } else { 3 },
                    daily_views: 500,
                };
                let weight = match pacing {
                    Some(snapshot) if id % 5 != 0 => snapshot.weight(base, live, now),
                    _ => base,
                };
                if id % 7 == 0 || id % 5 == 0 || now > NOW + 300 {
                    assert_eq!(weight, base);
                }
                (
                    Source::Editorial,
                    weight,
                    Some((live.campaign_id, live.revision)),
                )
            } else {
                (Source::Organic, 1, None)
            };
            Entry {
                candidate: Candidate {
                    book_id: id,
                    owner_user_id: owner,
                    source,
                    weight,
                },
                receipt,
            }
        })
        .collect()
}

fn snapshot() -> PacingSnapshot {
    PacingSnapshot::new(
        (1..=256_i64)
            .map(|id| {
                let target = CampaignTarget {
                    campaign_id: 1_000 + id,
                    book_id: id,
                    revision: 3,
                    daily_views: 500,
                };
                let evidence = Evidence {
                    campaign_id: target.campaign_id,
                    book_id: id,
                    until_epoch: UNTIL,
                    checked_at_epoch: NOW,
                    observed_views: match id % 4 {
                        0 => Some(0),
                        1 => Some(2_000),
                        2 => None,
                        _ => Some(500),
                    },
                };
                (target, evidence)
            })
            .collect(),
    )
    .expect("bounded, distinct campaign targets")
}

fn selection(input: &[Entry], seed: i64) -> (Vec<Entry>, [u32; 3]) {
    let candidates: Vec<_> = input.iter().map(|entry| entry.candidate).collect();
    let result = allocate(&candidates, Policy::mixed_preview(), seed).unwrap();
    let selected: Vec<_> = result.indices.iter().map(|&i| input[i].clone()).collect();
    assert_eq!(selected.len(), 40);
    assert_eq!(
        selected
            .iter()
            .map(|entry| entry.candidate.book_id)
            .collect::<BTreeSet<_>>()
            .len(),
        40
    );
    let mut owners = BTreeMap::<Option<i64>, u32>::new();
    let mut editorial = 0;
    for entry in &selected {
        *owners.entry(entry.candidate.owner_user_id).or_default() += 1;
        match entry.candidate.source {
            Source::Editorial => {
                editorial += 1;
                let (campaign, revision) = entry.receipt.unwrap();
                assert_eq!(campaign, entry.candidate.book_id + 1_000);
                assert!(matches!(revision, 3 | 4));
            }
            Source::Organic => assert!(entry.receipt.is_none()),
            Source::Paid => panic!("paid source disabled"),
        }
    }
    assert!(editorial <= 10);
    assert_eq!(result.requested_owner_cap, 12);
    assert!(owners
        .values()
        .all(|&count| count <= result.effective_owner_cap));
    (
        selected,
        [
            result.requested_owner_cap,
            result.effective_owner_cap,
            result.spacing_relaxations,
        ],
    )
}

#[test]
fn full_pool_cards_and_receipts_are_invariant_under_row_permutation() {
    let pacing = snapshot();
    let neutral = pool(0, None, NOW);
    let adjusted = pool(0, Some(&pacing), NOW);
    assert_ne!(neutral, adjusted, "pacing fixture must affect weights");
    assert_eq!(neutral, pool(0, Some(&pacing), NOW + 301));

    let mut comparisons = 0;
    for profile in 0..4 {
        for (sample, now) in [
            (None, NOW),
            (Some(&pacing), NOW),
            (Some(&pacing), NOW + 301),
        ] {
            let input = pool(profile, sample, now);
            let mut reversed = input.clone();
            reversed.reverse();
            let mut rotated = input.clone();
            rotated.rotate_left(173);
            // 197 and 512 are coprime: every index occurs exactly once.
            let permuted: Vec<_> = (0..512).map(|i| input[i * 197 % 512].clone()).collect();
            for seed in [i64::MIN, 0, 6_000_003, i64::MAX] {
                let expected = selection(&input, seed);
                for reordered in [&reversed, &rotated, &permuted] {
                    assert_eq!(selection(reordered, seed), expected);
                    comparisons += 1;
                }
                if profile == 1 {
                    assert_eq!(expected.1, [12, 40, 39]);
                }
            }
        }
    }
    assert_eq!(comparisons, 144);
}
