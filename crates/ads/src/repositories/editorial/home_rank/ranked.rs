//! M9b: exact rank selection for small Hide sets, with an M9a fallback.
//! No approximation to campaign count, rotation, or source exclusion.
use super::bitmap::CompactIndex;
use super::model::{Book, Selection, Viewer, EDITORIAL_LIMIT};
use std::mem::size_of;

const SMALL_HIDE_LIMIT: usize = 64;

struct CampaignRanks {
    ordered: Vec<u32>,
    // Sorted by book ordinal; the value is its rank in campaign order.
    inverse: Vec<(u32, u32)>,
}

impl CampaignRanks {
    fn build(ordered: Vec<u32>) -> Self {
        let mut inverse: Vec<_> = ordered
            .iter()
            .enumerate()
            .map(|(rank, &ordinal)| {
                (
                    ordinal,
                    u32::try_from(rank).expect("campaign rank exceeds u32"),
                )
            })
            .collect();
        inverse.sort_unstable_by_key(|&(ordinal, _)| ordinal);
        Self { ordered, inverse }
    }

    fn bytes(&self) -> usize {
        self.ordered.capacity() * size_of::<u32>()
            + self.inverse.capacity() * size_of::<(u32, u32)>()
    }

    fn select(&self, viewer: &Viewer) -> Vec<usize> {
        assert!(viewer.hidden.len() <= SMALL_HIDE_LIMIT);
        let mut excluded = Vec::with_capacity(viewer.hidden.len());
        for &ordinal in &viewer.hidden {
            if let Ok(ordinal) = u32::try_from(ordinal)
                && let Ok(i) = self.inverse.binary_search_by_key(&ordinal, |p| p.0)
            {
                excluded.push(self.inverse[i].1 as usize);
            }
        }
        excluded.sort_unstable();
        excluded.dedup();
        let count = self.ordered.len() - excluded.len();
        if count == 0 {
            return Vec::new();
        }
        let start =
            ((u128::from(viewer.bucket) * EDITORIAL_LIMIT as u128) % count as u128) as usize;
        // Translate a rank in the filtered list to one in the original list.
        let mut position = start;
        for &hidden in &excluded {
            if hidden > position {
                break;
            }
            position += 1;
        }
        let target = count.min(EDITORIAL_LIMIT);
        let mut selected = Vec::with_capacity(target);
        // At most target + excluded.len() visits, including wraparound.
        while selected.len() < target {
            if excluded.binary_search(&position).is_err() {
                selected.push(self.ordered[position] as usize);
            }
            position += 1;
            if position == self.ordered.len() {
                position = 0;
            }
        }
        selected
    }
}

pub struct RankedIndex {
    compact: CompactIndex,
    tiers: [CampaignRanks; 3],
}

impl RankedIndex {
    pub fn build(books: &[Book]) -> Self {
        let compact = CompactIndex::build(books);
        let tiers = std::array::from_fn(|level| {
            CampaignRanks::build(compact.eligible_campaigns(level as u8).collect())
        });
        Self { compact, tiers }
    }

    pub fn bytes(&self) -> usize {
        self.compact.bytes() + self.tiers.iter().map(CampaignRanks::bytes).sum::<usize>()
    }

    pub fn select(&self, books: &[Book], viewer: &Viewer) -> Selection {
        if !viewer.valid || viewer.all_hidden {
            return Selection::default();
        }
        if viewer.hidden.len() > SMALL_HIDE_LIMIT {
            return self.compact.select(books, viewer);
        }
        let active = self.tiers[usize::from(viewer.level)].select(viewer);
        self.compact
            .select_with_editorial(books, viewer, Some(active))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exhaustive_small_campaign_rank_and_wrap_parity() {
        for n in 0..=9 {
            let ordered: Vec<u32> = (0..n as u32).rev().collect();
            let index = CampaignRanks::build(ordered.clone());
            for mask in 0..(1_usize << n) {
                let hidden: Vec<_> = (0..n).filter(|i| mask & (1 << i) != 0).collect();
                for bucket in [0, 1, 2, 7, 1000, u64::MAX] {
                    let viewer = Viewer {
                        level: 0,
                        valid: true,
                        all_hidden: false,
                        hidden: hidden.clone(),
                        bucket,
                    };
                    let mut expected: Vec<_> = ordered
                        .iter()
                        .map(|&i| i as usize)
                        .filter(|&i| viewer.allows(i))
                        .collect();
                    if !expected.is_empty() {
                        let shift = ((u128::from(bucket) * EDITORIAL_LIMIT as u128)
                            % expected.len() as u128) as usize;
                        expected.rotate_left(shift);
                        expected.truncate(EDITORIAL_LIMIT);
                    }
                    assert_eq!(index.select(&viewer), expected);
                }
            }
        }
    }

    #[test]
    fn capped_rotation_and_excluded_rank_boundaries() {
        let ordered: Vec<u32> = (0..1000).rev().collect();
        let index = CampaignRanks::build(ordered.clone());
        for hidden in [
            vec![],
            vec![0, 999],
            (0..64).collect(),
            (936..1000).collect(),
        ] {
            for bucket in [0, 1, 2, 3, 1000, u64::MAX] {
                let viewer = Viewer {
                    level: 0,
                    valid: true,
                    all_hidden: false,
                    hidden: hidden.clone(),
                    bucket,
                };
                let mut expected: Vec<_> = ordered
                    .iter()
                    .map(|&i| i as usize)
                    .filter(|&i| viewer.allows(i))
                    .collect();
                let shift = ((u128::from(bucket) * EDITORIAL_LIMIT as u128)
                    % expected.len() as u128) as usize;
                expected.rotate_left(shift);
                expected.truncate(EDITORIAL_LIMIT);
                assert_eq!(index.select(&viewer), expected);
            }
        }
    }
}
