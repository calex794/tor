use super::{evaluate, Evidence, Target};
use std::collections::{BTreeMap, BTreeSet};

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

/// Numeric, process-local positive readership evidence. The C and F
/// aggregate owners qualify these IDs before publication. This does not
/// grant access, alter an editorial target or represent a user's profile.
#[derive(Clone, Debug)]
pub struct OrganicReadingSnapshot {
    captured_at: i64,
    books: BTreeSet<i64>,
}

impl OrganicReadingSnapshot {
    pub fn new(captured_at: i64, ids: Vec<i64>) -> Option<Self> {
        if captured_at <= 0 || ids.len() > 20 || ids.iter().any(|id| *id <= 0) {
            return None;
        }
        let count = ids.len();
        let books: BTreeSet<_> = ids.into_iter().collect();
        (books.len() == count).then_some(Self { captured_at, books })
    }

    fn weight(&self, book: i64, now: i64) -> u32 {
        if now >= self.captured_at
            && now.saturating_sub(self.captured_at) <= 120
            && now / 86400 == self.captured_at / 86400
            && self.books.contains(&book)
        {
            2
        } else {
            1
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct PacingSnapshot {
    entries: BTreeMap<i64, (CampaignTarget, Evidence)>,
    reading: Option<OrganicReadingSnapshot>,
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
        Some(Self {
            entries,
            reading: None,
        })
    }

    pub fn with_reading(mut self, reading: OrganicReadingSnapshot) -> Self {
        self.reading = Some(reading);
        self
    }

    /// Only organic weights can use this optional signal. A missing, old,
    /// or insufficient sample keeps the original positive lottery weight.
    pub fn organic_weight(&self, book: i64, now: i64) -> u32 {
        self.reading.as_ref().map_or(1, |r| r.weight(book, now))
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
    fn reading_boost_is_bounded_fresh_and_never_disables_a_candidate() {
        let day = 1_800_000_000 / 86400 * 86400;
        let now = day + 1000;
        let signal = OrganicReadingSnapshot::new(now, vec![7, 9]).unwrap();
        let snapshot = PacingSnapshot::default().with_reading(signal);
        assert_eq!(snapshot.organic_weight(7, now), 2);
        assert_eq!(snapshot.organic_weight(9, now + 120), 2);
        assert_eq!(snapshot.organic_weight(7, now + 121), 1);
        assert_eq!(snapshot.organic_weight(7, now - 1), 1);
        assert_eq!(snapshot.organic_weight(8, now), 1);
        let boundary = OrganicReadingSnapshot::new(day + 86399, vec![7]).unwrap();
        assert_eq!(boundary.weight(7, day + 86400), 1);
        assert!(OrganicReadingSnapshot::new(now, vec![7, 7]).is_none());
        assert!(OrganicReadingSnapshot::new(now, vec![0]).is_none());
        assert!(OrganicReadingSnapshot::new(now, (1..=21).collect()).is_none());
        assert_eq!(PacingSnapshot::default().organic_weight(7, now), 1);
    }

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
