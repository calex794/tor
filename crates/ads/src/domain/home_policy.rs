//! HOME-05F1: validated, nonfinancial mixed showcase settings.
use super::home_mix::{MixError, Policy};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HomePolicy {
    slots: u32,
    editorial_limit: u32,
    personalization_percent: u32,
    owner_percent: u32,
    minimum_organic_slots: u32,
}

impl HomePolicy {
    pub fn new(
        slots: u32,
        editorial_limit: u32,
        personalization_percent: u32,
        owner_percent: u32,
        minimum_organic_slots: u32,
    ) -> Result<Self, MixError> {
        if !(10..=40).contains(&slots)
            || editorial_limit > 10
            || editorial_limit > slots.div_ceil(2)
            || minimum_organic_slots > slots
            || editorial_limit > slots.saturating_sub(minimum_organic_slots)
            || personalization_percent > 100
            || !personalization_percent.is_multiple_of(5)
            || !(10..=100).contains(&owner_percent)
            || !owner_percent.is_multiple_of(5)
        {
            return Err(MixError::InvalidPolicy);
        }
        Ok(Self {
            slots,
            editorial_limit,
            personalization_percent,
            owner_percent,
            minimum_organic_slots,
        })
    }

    pub const fn slots(self) -> u32 {
        self.slots
    }

    pub const fn editorial_limit(self) -> u32 {
        self.editorial_limit
    }

    pub const fn personalization_percent(self) -> u32 {
        self.personalization_percent
    }

    pub const fn owner_percent(self) -> u32 {
        self.owner_percent
    }

    pub const fn minimum_organic_slots(self) -> u32 {
        self.minimum_organic_slots
    }

    /// The reserved organic places are a target for a full row; a shortage
    /// shortens the row. The hard source ceiling and spacing never relax.
    pub(crate) fn allocation_policy(self, organic_candidates: u32) -> Policy {
        Policy {
            slots: self.slots,
            paid_limit: 0,
            editorial_limit: self
                .editorial_limit
                .min(self.slots.saturating_sub(self.minimum_organic_slots))
                .min(organic_candidates.saturating_add(1)),
            owner_percent: self.owner_percent,
            owner_gap: 2,
        }
    }
}

impl Default for HomePolicy {
    fn default() -> Self {
        Self {
            slots: 40,
            editorial_limit: 10,
            personalization_percent: 80,
            owner_percent: 30,
            minimum_organic_slots: 30,
        }
    }
}

/// A revision doubles as the immutable administrative audit receipt.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HomePolicyRevision {
    pub revision: i64,
    pub previous_revision: Option<i64>,
    pub restored_from: Option<i64>,
    pub actor_id: Option<i64>,
    pub created_at: String,
    pub policy: HomePolicy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HomePolicyChange {
    Replace(HomePolicy),
    Restore { revision: i64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HomePolicyCommand {
    pub expected_revision: i64,
    pub change: HomePolicyChange,
}

impl HomePolicyCommand {
    pub fn valid(self) -> bool {
        self.expected_revision > 0
            && self.expected_revision < i64::MAX
            && match self.change {
                HomePolicyChange::Replace(_) => true,
                HomePolicyChange::Restore { revision } => {
                    revision > 0 && revision < self.expected_revision
                }
            }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_preserves_the_shipped_nonfinancial_policy() {
        let config = HomePolicy::default();
        assert_eq!(config.personalization_percent(), 80);
        assert_eq!(config.allocation_policy(100), Policy::mixed_preview());
        assert_eq!(config.allocation_policy(0).editorial_limit, 1);
    }

    #[test]
    fn invalid_or_contradictory_settings_are_rejected() {
        for args in [
            (9, 0, 80, 30, 0),
            (41, 10, 80, 30, 0),
            (40, 11, 80, 30, 0),
            (10, 6, 80, 30, 0),
            (40, 10, 81, 30, 30),
            (40, 10, 105, 30, 30),
            (40, 10, 80, 9, 30),
            (40, 10, 80, 31, 30),
            (40, 10, 80, 105, 30),
            (40, 10, 80, 30, 31),
            (40, 0, 80, 30, 41),
        ] {
            assert_eq!(
                HomePolicy::new(args.0, args.1, args.2, args.3, args.4),
                Err(MixError::InvalidPolicy)
            );
        }
    }

    #[test]
    fn bounds_never_enable_paid_or_impossible_spacing() {
        for slots in 10..=40 {
            for editorial in 0..=10 {
                for organic in 0..=slots {
                    if let Ok(config) = HomePolicy::new(slots, editorial, 0, 100, organic) {
                        for inventory in [0, 1, 2, 10, 512] {
                            let policy = config.allocation_policy(inventory);
                            assert_eq!(policy.paid_limit, 0);
                            assert!(policy.editorial_limit <= slots.div_ceil(2));
                            assert!(policy.editorial_limit <= slots - organic);
                            assert!(policy.editorial_limit <= inventory + 1);
                        }
                    }
                }
            }
        }
    }
}
