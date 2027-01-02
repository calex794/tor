//! Explicitly nonfinancial campaigns; dates are UTC instants, not browser time.
use serde::{Deserialize, Serialize};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};
use tor_contracts::exposure::PromotionSlot;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorialError {
    Invalid,
    Denied,
    NotFound,
    Conflict,
    Unavailable,
}

/// Verified again against A users, session and role inside every mutation.
#[derive(Clone)]
pub struct Administrator {
    pub user_id: i64,
    pub session_digest: [u8; 32],
}

/// Optional A identity used only for this response's live access and explicit Hide.
/// This value is neither persisted nor supplied to the anonymous observation port.
#[derive(Clone)]
pub struct Viewer {
    pub user_id: i64,
    pub session_digest: [u8; 32],
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    Create,
    Update,
    Activate,
    Pause,
    End,
}
impl Action {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Create => "create",
            Self::Update => "update",
            Self::Activate => "activate",
            Self::Pause => "pause",
            Self::End => "end",
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CampaignSpec {
    pub book_id: i64,
    pub slot: PromotionSlot,
    pub starts_at: String,
    pub ends_at: String,
    pub priority: i16,
    /// Optional nonfinancial target for a closed 24-hour observation window.
    pub daily_view_target: Option<i64>,
}
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct NormalizedSpec {
    pub(crate) book_id: i64,
    pub(crate) slot: PromotionSlot,
    pub(crate) starts_at: i64,
    pub(crate) ends_at: i64,
    pub(crate) priority: i16,
    // Preserve the serialized legacy command and its idempotency hash when absent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) daily_view_target: Option<i64>,
}
impl CampaignSpec {
    fn normalize(&self) -> Result<NormalizedSpec, EditorialError> {
        fn date(value: &str) -> Result<i64, EditorialError> {
            if value.len() > 40 {
                return Err(EditorialError::Invalid);
            }
            let time =
                OffsetDateTime::parse(value, &Rfc3339).map_err(|_| EditorialError::Invalid)?;
            if time.nanosecond() != 0 {
                return Err(EditorialError::Invalid);
            }
            Ok(time.unix_timestamp())
        }
        let starts_at = date(&self.starts_at)?;
        let ends_at = date(&self.ends_at)?;
        if self.book_id <= 0
            || !(0..=100).contains(&self.priority)
            || self
                .daily_view_target
                .is_some_and(|target| target <= 0 || self.slot != PromotionSlot::HomePromoStrip)
            || starts_at < 0
            || ends_at > 32_503_680_000
            || !(1..=366 * 86_400).contains(&(ends_at - starts_at))
        {
            return Err(EditorialError::Invalid);
        }
        Ok(NormalizedSpec {
            book_id: self.book_id,
            slot: self.slot,
            starts_at,
            ends_at,
            priority: self.priority,
            daily_view_target: self.daily_view_target,
        })
    }
}

#[derive(Clone, Debug)]
pub struct Command {
    pub action: Action,
    pub campaign_id: Option<i64>,
    pub expected_revision: i64,
    pub details: Option<CampaignSpec>,
}
#[derive(Clone, Debug, Serialize)]
pub struct NormalizedCommand {
    pub(crate) action: Action,
    pub(crate) campaign_id: Option<i64>,
    pub(crate) expected_revision: i64,
    pub(crate) details: Option<NormalizedSpec>,
}
impl Command {
    pub fn normalize(&self) -> Result<NormalizedCommand, EditorialError> {
        let valid_id = self.campaign_id.is_some_and(|id| id > 0);
        let valid = match self.action {
            Action::Create => self.campaign_id.is_none() && self.expected_revision == 0,
            _ => valid_id && (1..i64::MAX).contains(&self.expected_revision),
        };
        if !valid
            || matches!(self.action, Action::Create | Action::Update) != self.details.is_some()
        {
            return Err(EditorialError::Invalid);
        }
        Ok(NormalizedCommand {
            action: self.action,
            campaign_id: self.campaign_id,
            expected_revision: self.expected_revision,
            details: self
                .details
                .as_ref()
                .map(CampaignSpec::normalize)
                .transpose()?,
        })
    }
}
pub fn valid_command_key(value: &str) -> bool {
    value.len() == 43
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Receipt {
    pub campaign_id: i64,
    pub revision: i64,
}
#[derive(Clone, Debug)]
pub struct Campaign {
    pub id: i64,
    pub book_id: i64,
    pub title: String,
    pub slot: PromotionSlot,
    pub status: String,
    pub starts_at: String,
    pub ends_at: String,
    pub priority: i16,
    pub daily_view_target: Option<i64>,
    pub revision: i64,
    pub discoverable: bool,
}
/// A read-only lookup over the same materializable books as campaign creation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CampaignBookLookup<'a> {
    Id(i64),
    Title(&'a str),
}

impl CampaignBookLookup<'_> {
    pub fn validate(self) -> Result<(), EditorialError> {
        let valid = match self {
            Self::Id(id) => id > 0,
            Self::Title(title) => {
                let length = title.chars().count();
                (2..=100).contains(&length)
                    && !title.chars().any(char::is_control)
                    && title == title.trim()
            }
        };
        if valid {
            Ok(())
        } else {
            Err(EditorialError::Invalid)
        }
    }
}

#[derive(Clone, Debug)]
pub struct CampaignBook {
    pub id: i64,
    pub title: String,
}

#[derive(Clone, Debug, Default)]
pub struct CampaignBookMatches {
    pub items: Vec<CampaignBook>,
    pub has_more: bool,
}

/// Read-only filters are applied before the bounded campaign page.
#[derive(Clone, Copy, Debug, Default)]
pub struct CampaignFilter<'a> {
    pub after: Option<i64>,
    pub status: Option<&'a str>,
    pub book_id: Option<i64>,
}

impl CampaignFilter<'_> {
    pub fn validate(self) -> Result<(), EditorialError> {
        if self.after.is_some_and(|id| id <= 0)
            || self.book_id.is_some_and(|id| id <= 0)
            || self.status.is_some_and(|value| {
                !matches!(value, "draft" | "active" | "paused" | "ended")
            })
        {
            return Err(EditorialError::Invalid);
        }
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub struct CampaignPage {
    pub items: Vec<Campaign>,
    pub next_cursor: Option<i64>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditorialCard {
    pub campaign_id: i64,
    pub revision: i64,
    pub book_id: i64,
    pub title: String,
    pub slot: PromotionSlot,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HomeCard {
    Editorial(EditorialCard),
    Organic { book_id: i64, title: String },
}

impl HomeCard {
    pub fn book_id(&self) -> i64 {
        match self {
            Self::Editorial(card) => card.book_id,
            Self::Organic { book_id, .. } => *book_id,
        }
    }

    pub fn is_editorial(&self) -> bool {
        matches!(self, Self::Editorial(_))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn spec() -> CampaignSpec {
        CampaignSpec {
            book_id: 4,
            slot: PromotionSlot::HomeFeatured,
            starts_at: "2026-11-11T00:00:00Z".into(),
            ends_at: "2026-11-12T00:00:00Z".into(),
            priority: 1,
            daily_view_target: None,
        }
    }
    #[test]
    fn campaign_filters_are_bounded_and_typed() {
        for status in ["draft", "active", "paused", "ended"] {
            assert!(CampaignFilter {
                status: Some(status),
                book_id: Some(5),
                after: Some(10),
            }.validate().is_ok());
        }
        assert!(CampaignFilter {
            status: Some("invalid"),
            ..Default::default()
        }.validate().is_err());
        assert!(CampaignFilter {
            book_id: Some(0),
            ..Default::default()
        }.validate().is_err());
    }

    #[test]
    fn action_labels_are_const_and_stable() {
        const LABELS: [&str; 5] = [
            Action::Create.as_str(),
            Action::Update.as_str(),
            Action::Activate.as_str(),
            Action::Pause.as_str(),
            Action::End.as_str(),
        ];
        assert_eq!(LABELS, ["create", "update", "activate", "pause", "end"]);
    }

    #[test]
    fn schedule_normalizes_instants_and_rejects_ambiguous_or_unbounded_values() {
        let original = spec();
        let mut equivalent = spec();
        equivalent.starts_at = "2026-11-11T05:00:00+05:00".into();
        assert_eq!(original.normalize(), equivalent.normalize());
        for bad in ["2026-11-11T00:00:00", "2026-11-11T00:00:00.1Z", "garbage"] {
            equivalent.starts_at = bad.into();
            assert_eq!(equivalent.normalize(), Err(EditorialError::Invalid));
        }
        equivalent = spec();
        equivalent.ends_at = equivalent.starts_at.clone();
        assert_eq!(equivalent.normalize(), Err(EditorialError::Invalid));
        equivalent = spec();
        equivalent.ends_at = "2028-01-01T00:00:00Z".into();
        assert_eq!(equivalent.normalize(), Err(EditorialError::Invalid));
    }
    #[test]
    fn optional_target_preserves_legacy_hash_shape_and_is_top_slot_only() {
        let mut original = spec();
        let normalized = original.normalize().unwrap();
        let legacy = format!(
            r#"{{"book_id":4,"slot":"home_featured","starts_at":{},"ends_at":{},"priority":1}}"#,
            normalized.starts_at, normalized.ends_at
        );
        assert_eq!(serde_json::to_string(&normalized).unwrap(), legacy);
        original.daily_view_target = Some(500);
        assert_eq!(original.normalize(), Err(EditorialError::Invalid));
        original.slot = PromotionSlot::HomePromoStrip;
        assert_eq!(original.normalize().unwrap().daily_view_target, Some(500));
        original.daily_view_target = Some(0);
        assert_eq!(original.normalize(), Err(EditorialError::Invalid));
        original.daily_view_target = Some(-1);
        assert_eq!(original.normalize(), Err(EditorialError::Invalid));
    }

    #[test]
    fn commands_are_typed_and_do_not_accept_money_or_paid_slots() {
        let create = Command {
            action: Action::Create,
            campaign_id: None,
            expected_revision: 0,
            details: Some(spec()),
        };
        assert!(create.normalize().is_ok());
        assert!(Command {
            action: Action::Activate,
            ..create
        }
        .normalize()
        .is_err());
        assert_eq!(
            "home_promo_strip".parse::<PromotionSlot>(),
            Ok(PromotionSlot::HomePromoStrip)
        );
        assert!("catalog_listing".parse::<PromotionSlot>().is_err());
        assert!("search_results".parse::<PromotionSlot>().is_err());
        assert!(valid_command_key(&"a".repeat(43)));
        assert!(!valid_command_key(&"a".repeat(42)));
    }
}
