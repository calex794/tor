//! BOOK-STATE / #2172: target Book-level eligibility, independent of actor ACL.
//! A positive result is necessary, never sufficient, for a live operation.
//! The existing access::decide_read and owning SQL/transactional guards remain
//! authoritative until their consumers are migrated and accepted individually.

use std::str::FromStr;

/// Informational progress only. Never an input to access, money or scheduling.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TranslationStatus {
    Ongoing,
    Completed,
    Paused,
    Abandoned,
}

impl TranslationStatus {
    pub const ALL: [Self; 4] = [
        Self::Ongoing,
        Self::Completed,
        Self::Paused,
        Self::Abandoned,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ongoing => "ongoing",
            Self::Completed => "completed",
            Self::Paused => "paused",
            Self::Abandoned => "abandoned",
        }
    }
}

impl FromStr for TranslationStatus {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|status| status.as_str() == value)
            .ok_or(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RegistrationState {
    Pending,
    Rejected,
    Approved,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RemovalState {
    Current,
    Pending,
    OrdinaryDeleted,
}

/// Effective trusted facts, NOT the persisted restriction records themselves.
/// Each restriction may coexist with the others. Expiration/authority/history
/// are resolved by the owning service before constructing these facts.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct BookRestrictions {
    pub hidden: bool,
    pub blocked: bool,
    pub admin_hold: bool,
    pub hard_deleted: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BookStateFacts {
    pub registration: RegistrationState,
    pub removal: RemovalState,
    pub restrictions: BookRestrictions,
}

/// Only Book-state eligibility; never creates a purchase, FREE pin, Layer
/// entitlement or signed grant. Age, guest policy, chapter state, publication
/// receipt, live role/session, price, term, immutable edition and other owning
/// guards must still be checked in their respective transactional paths.
/// Unknown or unverified persisted facts must not be converted into approvals.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BookStateEligibility {
    pub discover: bool,
    pub direct_current_read: bool,
    pub direct_chapter_purchase: bool,
    pub add_to_library: bool,
    pub retained_direct_edition: bool,
    pub historical_layer_candidate: bool,
    pub new_layer_offer: bool,
    pub release_chapter: bool,
    pub auto_open_paid: bool,
    pub edit_chapter: bool,
    pub edit_price: bool,
    pub edit_contributors: bool,
    pub transfer_owner: bool,
    pub advertise: bool,
}

impl BookStateFacts {
    pub const fn eligibility(self) -> BookStateEligibility {
        let r = self.restrictions;
        let hard_denied = r.blocked || r.admin_hold || r.hard_deleted;
        let approved = matches!(self.registration, RegistrationState::Approved);
        let current = matches!(self.removal, RemovalState::Current);
        let pending_removal = matches!(self.removal, RemovalState::Pending);
        let discover = approved && current && !hard_denied && !r.hidden;
        let direct = approved && (current || pending_removal) && !hard_denied && !r.hidden;
        let retained = approved && !hard_denied;
        let manage = current && !hard_denied;

        BookStateEligibility {
            discover,
            direct_current_read: direct,
            direct_chapter_purchase: direct,
            add_to_library: direct,
            retained_direct_edition: retained,
            historical_layer_candidate: retained,
            new_layer_offer: discover,
            release_chapter: discover,
            auto_open_paid: discover,
            edit_chapter: manage,
            edit_price: manage || (approved && pending_removal && !hard_denied),
            edit_contributors: manage,
            transfer_owner: manage,
            advertise: discover,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REGISTRATIONS: [RegistrationState; 3] = [
        RegistrationState::Pending,
        RegistrationState::Rejected,
        RegistrationState::Approved,
    ];
    const REMOVALS: [RemovalState; 3] = [
        RemovalState::Current,
        RemovalState::Pending,
        RemovalState::OrdinaryDeleted,
    ];

    #[test]
    fn translation_values_are_strict_and_do_not_encode_system_state() {
        for status in TranslationStatus::ALL {
            assert_eq!(status.as_str().parse(), Ok(status));
        }
        for invalid in [
            "",
            "planned",
            "in_progress",
            "on_hiatus",
            "pending_deletion",
            "ordinary_deleted",
            "hidden",
            "blocked",
            "completed ",
        ] {
            assert!(invalid.parse::<TranslationStatus>().is_err(), "{invalid}");
        }
    }

    #[test]
    fn book_state_matrix_covers_every_combination() {
        let mut cases = 0;
        for registration in REGISTRATIONS {
            for removal in REMOVALS {
                for mask in 0..16 {
                    let restrictions = BookRestrictions {
                        hidden: mask & 1 != 0,
                        blocked: mask & 2 != 0,
                        admin_hold: mask & 4 != 0,
                        hard_deleted: mask & 8 != 0,
                    };
                    let state = BookStateFacts {
                        registration,
                        removal,
                        restrictions,
                    };
                    let e = state.eligibility();
                    let expected_public = registration == RegistrationState::Approved
                        && removal == RemovalState::Current
                        && mask == 0;
                    let expected_direct = registration == RegistrationState::Approved
                        && removal != RemovalState::OrdinaryDeleted
                        && mask == 0;
                    let expected_retained = registration == RegistrationState::Approved
                        && mask <= 1;
                    let expected_edit = removal == RemovalState::Current && mask <= 1;
                    let expected_price = expected_edit
                        || (registration == RegistrationState::Approved
                            && removal == RemovalState::Pending
                            && mask <= 1);
                    assert_eq!(
                        e,
                        BookStateEligibility {
                            discover: expected_public,
                            direct_current_read: expected_direct,
                            direct_chapter_purchase: expected_direct,
                            add_to_library: expected_direct,
                            retained_direct_edition: expected_retained,
                            historical_layer_candidate: expected_retained,
                            new_layer_offer: expected_public,
                            release_chapter: expected_public,
                            auto_open_paid: expected_public,
                            edit_chapter: expected_edit,
                            edit_price: expected_price,
                            edit_contributors: expected_edit,
                            transfer_owner: expected_edit,
                            advertise: expected_public,
                        },
                        "{state:?}"
                    );
                    cases += 1;
                }
            }
        }
        assert_eq!(cases, 144);
    }

    #[test]
    fn independent_restrictions_and_pending_removal_do_not_leak_discovery() {
        let mut state = BookStateFacts {
            registration: RegistrationState::Approved,
            removal: RemovalState::Pending,
            restrictions: BookRestrictions {
                hidden: true,
                blocked: true,
                ..BookRestrictions::default()
            },
        };
        assert!(!state.eligibility().retained_direct_edition);
        state.restrictions.blocked = false;
        let hidden = state.eligibility();
        assert!(hidden.retained_direct_edition);
        assert!(!hidden.direct_chapter_purchase);
        assert!(!hidden.discover);
        state.restrictions.hidden = false;
        let pending = state.eligibility();
        assert!(pending.direct_chapter_purchase);
        assert!(pending.add_to_library);
        assert!(!pending.discover);
        assert!(!pending.new_layer_offer);
        assert!(!pending.release_chapter);
        assert!(!pending.auto_open_paid);
        assert!(!pending.edit_contributors);
        state.removal = RemovalState::OrdinaryDeleted;
        let removed = state.eligibility();
        assert!(removed.retained_direct_edition);
        assert!(!removed.direct_chapter_purchase);
        assert!(!removed.add_to_library);
    }
}
