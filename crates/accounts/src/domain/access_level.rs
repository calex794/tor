//! Server-derived effective account level. Values cannot be set by a
//! browser request; adult opt-in and pro_adult grants are separate A facts.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum EffectiveUserTier {
    Basic,
    Adult,
    ProAdult,
}

impl EffectiveUserTier {
    pub const fn as_persisted(self) -> &'static str {
        match self {
            Self::Basic => "basic",
            Self::Adult => "adult",
            Self::ProAdult => "pro_adult",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn persisted_tier_labels_are_const_and_stable() {
        const LABELS: [&str; 3] = [
            EffectiveUserTier::Basic.as_persisted(),
            EffectiveUserTier::Adult.as_persisted(),
            EffectiveUserTier::ProAdult.as_persisted(),
        ];
        assert_eq!(LABELS, ["basic", "adult", "pro_adult"]);
    }
}
