use super::{evaluate, Evidence, Target};
use std::collections::BTreeMap;

const MAX_TARGETS: usize = 256;

/// Target identity comes from the current campaign owner, not the browser.
/// A later revision (including pause/resume) invalidates cached evidence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CampaignTarget {
    pub campaign_id: i64,
    pub book_id: i64,
    pub revision: i64,
    pub daily_views: u64,
}

#[derive(Clone, Debug, Default)]
pub struct PacingSnapshot {
    entries: BTreeMap<i64, (CampaignTarget, Evidence)>,
}

impl PacingSnapshot {
    pub fn new(records: Vec<(CampaignTarget, Evidence)>) -> Option<Self> {
        if records.len() > MAX_TARGETS {
            return None;
        }
        let mut entries = BTreeMap::new();
        for (target, evidence) in records {
            if target.campaign_id <= 0
                || target.book_id <= 0
                || target.revision <= 0
                || target.daily_views == 0
                || evidence.campaign_id != target.campaign_id
                || evidence.book_id != target.book_id
                || entries
                    .insert(target.campaign_id, (target, evidence))
                    .is_some()
            {
                return None;
            }
        }
        Some(Self { entries })
    }

    /// The repository has separately proved current schedule and revision
    /// cover the entire closed observation window in its serving transaction.
    pub fn weight(&self, base: u32, live: CampaignTarget, now_epoch: i64) -> u32 {
        let Some((cached, evidence)) = self.entries.get(&live.campaign_id) else {
            return base;
        };
        if *cached != live {
            return base;
        }
        evaluate(
            Some(Target {
                campaign_id: live.campaign_id,
                book_id: live.book_id,
                until_epoch: evidence.until_epoch,
                views: live.daily_views,
            }),
            Some(*evidence),
            now_epoch,
        )
        .weight(base)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_fresh_matching_revision_target_and_scope_adjust_weight() {
        let until = 1_800_000_000;
        let now = until + 1000;
        let target = CampaignTarget {
            campaign_id: 17,
            book_id: 9,
            revision: 3,
            daily_views: 500,
        };
        let evidence = Evidence {
            campaign_id: 17,
            book_id: 9,
            until_epoch: until,
            checked_at_epoch: now,
            observed_views: Some(250),
        };
        let snapshot = PacingSnapshot::new(vec![(target, evidence)]).unwrap();
        assert_eq!(snapshot.weight(100, target, now), 200);
        assert_eq!(snapshot.weight(0, target, now), 0);
        for changed in [
            CampaignTarget {
                revision: 4,
                ..target
            },
            CampaignTarget {
                daily_views: 250,
                ..target
            },
            CampaignTarget {
                book_id: 10,
                ..target
            },
            CampaignTarget {
                campaign_id: 18,
                ..target
            },
        ] {
            assert_eq!(snapshot.weight(100, changed, now), 100);
        }
        assert_eq!(snapshot.weight(100, target, now + 301), 100);
        let unknown = Evidence {
            observed_views: None,
            ..evidence
        };
        assert_eq!(
            PacingSnapshot::new(vec![(target, unknown)])
                .unwrap()
                .weight(100, target, now),
            100
        );
        assert!(PacingSnapshot::new(vec![(target, evidence), (target, evidence)]).is_none());
    }
}
