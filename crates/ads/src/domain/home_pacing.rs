//! HOME-04A: nonfinancial pacing over a qualified, closed observation window.
//! No default target, reader identity, database access or payment authority.
mod snapshot;
pub use snapshot::{CampaignTarget, PacingSnapshot};

const WINDOW_SECONDS: i64 = 86_400;
const SCALE: u32 = 1_000;
const MIN_MULTIPLIER: u32 = 300;
const MAX_MULTIPLIER: u32 = 2_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    pub campaign_id: i64,
    pub book_id: i64,
    /// The caller must attest that the target applies to this entire window.
    pub until_epoch: i64,
    pub views: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Evidence {
    pub campaign_id: i64,
    pub book_id: i64,
    pub until_epoch: i64,
    pub checked_at_epoch: i64,
    /// None means unknown, not zero. Only the aggregate owner qualifies views.
    pub observed_views: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Applied,
    MissingTarget,
    UnknownEvidence,
    IncompatibleWindow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pacing {
    pub multiplier_per_mille: u32,
    pub reason: Reason,
}

impl Pacing {
    const fn neutral(reason: Reason) -> Self {
        Self {
            multiplier_per_mille: SCALE,
            reason,
        }
    }

    /// Keep a disabled weight disabled and a positive weight positive.
    /// Use a wide intermediate and saturate instead of overflowing.
    pub fn weight(self, base: u32) -> u32 {
        if base == 0 {
            return 0;
        }
        let scaled =
            (u64::from(base) * u64::from(self.multiplier_per_mille) + 500) / u64::from(SCALE);
        u32::try_from(scaled.max(1)).unwrap_or(u32::MAX)
    }
}

/// A target is a plan for observed card views in the exact closed UTC window,
/// never a promised impression count. Missing or stale evidence stays neutral.
/// Formula: clamp(target / max(0.1 * target, observed), 0.3, 2.0).
pub fn evaluate(target: Option<Target>, evidence: Option<Evidence>, now_epoch: i64) -> Pacing {
    let Some(target) = target.filter(|t| t.views > 0) else {
        return Pacing::neutral(Reason::MissingTarget);
    };
    let Some(evidence) = evidence else {
        return Pacing::neutral(Reason::UnknownEvidence);
    };
    // Same one-day closed window as FLOW. An old cached sample cannot
    // silently become the next hour's evidence.
    let latest_boundary = now_epoch
        .checked_sub(900)
        .filter(|epoch| *epoch >= WINDOW_SECONDS)
        .map(|epoch| epoch / 3_600 * 3_600);
    let valid = target.campaign_id > 0
        && target.book_id > 0
        && evidence.campaign_id == target.campaign_id
        && evidence.book_id == target.book_id
        && evidence.until_epoch == target.until_epoch
        && Some(evidence.until_epoch) == latest_boundary
        && evidence.checked_at_epoch >= evidence.until_epoch.saturating_add(902)
        && evidence.checked_at_epoch <= now_epoch
        && now_epoch.saturating_sub(evidence.checked_at_epoch) <= 300;
    if !valid {
        return Pacing::neutral(Reason::IncompatibleWindow);
    }
    let Some(observed) = evidence.observed_views else {
        return Pacing::neutral(Reason::UnknownEvidence);
    };
    // For observed <= target/2 the maximum clamp dominates the 0.1 floor.
    // Avoid division by zero, floating-point rounding and large count overflow.
    let numerator = u128::from(target.views) * u128::from(SCALE);
    let ratio = if observed == 0 {
        u128::from(MAX_MULTIPLIER)
    } else {
        numerator / u128::from(observed)
    };
    Pacing {
        multiplier_per_mille: ratio.clamp(u128::from(MIN_MULTIPLIER), u128::from(MAX_MULTIPLIER))
            as u32,
        reason: Reason::Applied,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const UNTIL: i64 = 1_800_000_000;
    const NOW: i64 = UNTIL + 1_000;

    fn target(views: u64) -> Target {
        Target {
            campaign_id: 17,
            book_id: 3,
            until_epoch: UNTIL,
            views,
        }
    }

    fn evidence(views: Option<u64>) -> Evidence {
        Evidence {
            campaign_id: 17,
            book_id: 3,
            until_epoch: UNTIL,
            checked_at_epoch: NOW,
            observed_views: views,
        }
    }

    #[test]
    fn bounded_ratio_is_monotone_and_uses_qualified_zero_only() {
        for (observed, expected) in [
            (0, 2000),
            (250, 2000),
            (500, 1000),
            (1000, 500),
            (5000, 300),
        ] {
            let actual = evaluate(Some(target(500)), Some(evidence(Some(observed))), NOW);
            assert_eq!(actual.reason, Reason::Applied);
            assert_eq!(actual.multiplier_per_mille, expected);
        }
        assert_eq!(
            evaluate(Some(target(500)), Some(evidence(None)), NOW),
            Pacing::neutral(Reason::UnknownEvidence)
        );
        assert_eq!(
            evaluate(None, Some(evidence(Some(0))), NOW),
            Pacing::neutral(Reason::MissingTarget)
        );
        assert_eq!(
            evaluate(Some(target(0)), Some(evidence(Some(0))), NOW),
            Pacing::neutral(Reason::MissingTarget)
        );
    }

    #[test]
    fn mismatched_campaign_book_window_or_stale_sample_stays_neutral() {
        let good = evidence(Some(0));
        for bad in [
            Evidence {
                campaign_id: 18,
                ..good
            },
            Evidence {
                book_id: 4,
                ..good
            },
            Evidence {
                until_epoch: UNTIL - 3600,
                ..good
            },
            Evidence {
                checked_at_epoch: NOW + 1,
                ..good
            },
            Evidence {
                checked_at_epoch: UNTIL + 901,
                ..good
            },
        ] {
            assert_eq!(
                evaluate(Some(target(500)), Some(bad), NOW),
                Pacing::neutral(Reason::IncompatibleWindow)
            );
        }
        assert_eq!(
            evaluate(Some(target(500)), Some(good), NOW + 301),
            Pacing::neutral(Reason::IncompatibleWindow)
        );
        assert_eq!(
            evaluate(Some(target(500)), Some(good), NOW + 3600),
            Pacing::neutral(Reason::IncompatibleWindow)
        );
    }

    #[test]
    fn extreme_counts_and_weights_are_safe_and_disable_is_preserved() {
        let max = evaluate(Some(target(u64::MAX)), Some(evidence(Some(1))), NOW);
        assert_eq!(max.multiplier_per_mille, 2000);
        assert_eq!(max.weight(u32::MAX), u32::MAX);
        assert_eq!(max.weight(0), 0);
        let min = evaluate(Some(target(1)), Some(evidence(Some(u64::MAX))), NOW);
        assert_eq!(min.multiplier_per_mille, 300);
        assert_eq!(min.weight(1), 1);
        assert_eq!(min.weight(100), 30);
    }
}
