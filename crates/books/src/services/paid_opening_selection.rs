//! #1467 exact effective configuration; no persistence or automatic enabling.
use super::{
    authoring::AuthorError,
    paid_free_opening::{OpeningCap, PaidOpeningPolicy},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PaidOpeningConfiguration {
    pub policy: PaidOpeningPolicy,
    /// Initial setting only. An existing execution cap may already be lower.
    pub configured_cap: OpeningCap,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum BookPaidOpeningMode {
    #[default]
    Off,
    Inherit,
    Override(PaidOpeningConfiguration),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PaidOpeningAccountDefault {
    pub owner_id: i64,
    pub revision: i64,
    pub configuration: PaidOpeningConfiguration,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PaidOpeningBookSelection {
    pub book_id: i64,
    pub owner_id: i64,
    /// S030 event-based revision, not an actor ID or an edit revision.
    pub ownership_revision: i64,
    /// Revision of this book's opening selection, including changes to Off.
    pub selection_revision: i64,
    pub mode: BookPaidOpeningMode,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PaidOpeningAuthorityStamp {
    pub book_id: i64,
    pub owner_id: i64,
    pub ownership_revision: i64,
    pub selection_revision: i64,
    pub account_revision: Option<i64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct EffectivePaidOpening {
    selection: PaidOpeningBookSelection,
    account_revision: Option<i64>,
    configuration: Option<PaidOpeningConfiguration>,
}

impl PaidOpeningBookSelection {
    /// Resolve only from authoritative values loaded under the Book fence.
    /// No implicit migration of an existing book into an enabled schedule.
    pub fn effective(
        self,
        account: Option<PaidOpeningAccountDefault>,
    ) -> Result<EffectivePaidOpening, AuthorError> {
        if self.book_id <= 0
            || self.owner_id <= 0
            || self.ownership_revision <= 0
            || self.selection_revision <= 0
        {
            return Err(AuthorError::Invalid);
        }
        let (account_revision, configuration) = match self.mode {
            BookPaidOpeningMode::Off => (None, None),
            BookPaidOpeningMode::Override(configuration) => (None, Some(configuration)),
            BookPaidOpeningMode::Inherit => match account {
                None => (None, None),
                Some(account) if account.owner_id != self.owner_id || account.revision <= 0 => {
                    return Err(AuthorError::Conflict);
                }
                Some(account) => (Some(account.revision), Some(account.configuration)),
            },
        };
        Ok(EffectivePaidOpening {
            selection: self,
            account_revision,
            configuration,
        })
    }
}

impl EffectivePaidOpening {
    pub fn execution_source(self) -> Option<(PaidOpeningAuthorityStamp, PaidOpeningConfiguration)> {
        let config = self.configuration?;
        (self.budget(0, OpeningCap::Unlimited) > 0).then_some((
            PaidOpeningAuthorityStamp {
                book_id: self.selection.book_id,
                owner_id: self.selection.owner_id,
                ownership_revision: self.selection.ownership_revision,
                selection_revision: self.selection.selection_revision,
                account_revision: self.account_revision,
            },
            config,
        ))
    }

    /// Compare a previously read effective selection with a fresh resolution.
    /// Passing this check does not reset or construct an execution cap.
    pub fn require_current(self, live: Self) -> Result<(), AuthorError> {
        if self == live {
            Ok(())
        } else {
            Err(AuthorError::Conflict)
        }
    }

    /// The caller reads the already materialized, book-specific counter.
    /// Never spend or refill the account template to plan a later slot.
    pub fn budget(self, already_verified: u32, remaining: OpeningCap) -> u32 {
        self.configuration.map_or(0, |configuration| {
            configuration.policy.new_opening_budget(
                already_verified,
                bounded_cap(configuration.configured_cap, remaining),
            )
        })
    }
}

fn bounded_cap(configured: OpeningCap, remaining: OpeningCap) -> OpeningCap {
    match (configured, remaining) {
        (OpeningCap::Remaining(a), OpeningCap::Remaining(b)) => OpeningCap::Remaining(a.min(b)),
        (OpeningCap::Unlimited, value) | (value, OpeningCap::Unlimited) => value,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn selection(mode: BookPaidOpeningMode) -> PaidOpeningBookSelection {
        PaidOpeningBookSelection {
            book_id: 14,
            owner_id: 7,
            ownership_revision: 1,
            selection_revision: 1,
            mode,
        }
    }

    fn account(revision: i64, cap: i32) -> PaidOpeningAccountDefault {
        PaidOpeningAccountDefault {
            owner_id: 7,
            revision,
            configuration: PaidOpeningConfiguration {
                policy: PaidOpeningPolicy::new(true, 3, 2, "23:50").unwrap(),
                configured_cap: OpeningCap::from_setting(cap).unwrap(),
            },
        }
    }

    #[test]
    fn enot_opening_selection_off_missing_and_override() {
        let config = account(1, -1);
        let explicit = selection(BookPaidOpeningMode::Off)
            .effective(Some(config))
            .unwrap();
        assert_eq!(explicit.budget(0, OpeningCap::Unlimited), 0);
        let missing = selection(BookPaidOpeningMode::Inherit)
            .effective(None)
            .unwrap();
        assert_eq!(missing.budget(0, OpeningCap::Unlimited), 0);
        let own = selection(BookPaidOpeningMode::Override(config.configuration));
        let effective = own.effective(Some(config)).unwrap();
        assert_eq!(effective.budget(0, OpeningCap::Unlimited), 3);
        assert_eq!(
            effective.require_current(own.effective(Some(account(2, 0))).unwrap()),
            Ok(())
        );
    }

    #[test]
    fn enot_opening_selection_uses_book_remaining_not_account_seed() {
        let book = selection(BookPaidOpeningMode::Inherit);
        let effective = book.effective(Some(account(1, 5))).unwrap();
        assert_eq!(effective.budget(1, OpeningCap::Remaining(4)), 2);
        assert_eq!(effective.budget(1, OpeningCap::Remaining(1)), 1);
        assert_eq!(effective.budget(0, OpeningCap::Remaining(0)), 0);
        let zero = book.effective(Some(account(2, 0))).unwrap();
        assert_eq!(zero.budget(0, OpeningCap::Unlimited), 0);
        let limited = book.effective(Some(account(3, 1))).unwrap();
        assert_eq!(limited.budget(0, OpeningCap::Unlimited), 1);
    }

    #[test]
    fn enot_opening_selection_rejects_stale_inheritance_and_owner_aba() {
        let book = selection(BookPaidOpeningMode::Inherit);
        let account_before = account(1, 2);
        let saved = book.effective(Some(account_before)).unwrap();
        let same_values_new_account_revision = book.effective(Some(account(2, 2))).unwrap();
        assert_eq!(
            saved.require_current(same_values_new_account_revision),
            Err(AuthorError::Conflict)
        );
        let foreign = PaidOpeningAccountDefault {
            owner_id: 8,
            ..account_before
        };
        assert_eq!(book.effective(Some(foreign)), Err(AuthorError::Conflict));
        let restored_owner = PaidOpeningBookSelection {
            ownership_revision: 11,
            ..book
        }
        .effective(Some(account_before))
        .unwrap();
        assert_eq!(
            saved.require_current(restored_owner),
            Err(AuthorError::Conflict)
        );
        let another_book = PaidOpeningBookSelection {
            book_id: 15,
            ..book
        }
        .effective(Some(account_before))
        .unwrap();
        assert_eq!(
            saved.require_current(another_book),
            Err(AuthorError::Conflict)
        );
    }
}
