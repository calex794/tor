//! #1467: plan a bounded opening slot; no chapter mutation or authorization.
//! The caller supplies dates/minutes already resolved in Europe/Moscow.
//! Only a future verified publication transaction may charge the cap.

use super::{
    authoring::AuthorError,
    book_delayed_schedule::{on_cadence_day, parse_publication_times},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct MoscowOpeningMinute {
    day: i32,
    minute: i32,
}

impl MoscowOpeningMinute {
    /// An ordinal local calendar day and minute since local midnight.
    pub fn new(day: i32, minute: i32) -> Result<Self, AuthorError> {
        if !(0..1440).contains(&minute) {
            return Err(AuthorError::Invalid);
        }
        Ok(Self { day, minute })
    }

    pub fn day(self) -> i32 {
        self.day
    }

    pub fn minute(self) -> i32 {
        self.minute
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OpeningCap {
    Unlimited,
    Remaining(u32),
}

impl OpeningCap {
    pub fn from_setting(value: i32) -> Result<Self, AuthorError> {
        match value {
            -1 => Ok(Self::Unlimited),
            _ => u32::try_from(value)
                .map(Self::Remaining)
                .map_err(|_| AuthorError::Invalid),
        }
    }

    /// Compute the cap to persist with the verified transition receipt in the
    /// same transaction. Failed attempts never count as completed openings.
    pub fn after_verified_openings(self, count: u32) -> Result<Self, AuthorError> {
        match self {
            Self::Unlimited => Ok(self),
            Self::Remaining(remaining) => remaining
                .checked_sub(count)
                .map(Self::Remaining)
                .ok_or(AuthorError::Conflict),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PaidOpeningPolicy {
    enabled: bool,
    per_slot: u32,
    interval_days: i32,
    minute: i32,
}

impl PaidOpeningPolicy {
    pub fn new(
        enabled: bool,
        per_slot: i32,
        interval_days: i32,
        moscow_time: &str,
    ) -> Result<Self, AuthorError> {
        if per_slot <= 0 || interval_days <= 0 {
            return Err(AuthorError::Invalid);
        }
        let minutes = parse_publication_times(&[moscow_time.to_owned()])?;
        Ok(Self {
            enabled,
            per_slot: u32::try_from(per_slot).map_err(|_| AuthorError::Invalid)?,
            interval_days,
            minute: minutes[0],
        })
    }

    pub fn scheduled_minute(self) -> i32 {
        self.minute
    }

    /// Plan the first slot no earlier than the current local minute,
    /// preserving the calendar anchor. A scheduler must not use this to skip
    /// or reassign a slot it has already persisted.
    pub fn first_slot_at_or_after(
        self,
        anchor_day: i32,
        now: MoscowOpeningMinute,
        cap: OpeningCap,
    ) -> Result<Option<MoscowOpeningMinute>, AuthorError> {
        if self.new_opening_budget(0, cap) == 0 {
            return Ok(None);
        }
        let mut day = on_cadence_day(anchor_day, now.day, self.interval_days)?;
        if day == now.day && self.minute < now.minute {
            day = day
                .checked_add(self.interval_days)
                .ok_or(AuthorError::Invalid)?;
        }
        Ok(Some(MoscowOpeningMinute::new(day, self.minute)?))
    }

    /// Read the remaining budget without reserving or spending any of it.
    /// Both counts must come from the same locked policy and slot in storage.
    pub fn new_opening_budget(self, already_verified: u32, cap: OpeningCap) -> u32 {
        if !self.enabled {
            return 0;
        }
        let left_in_slot = self.per_slot.saturating_sub(already_verified);
        match cap {
            OpeningCap::Unlimited => left_in_slot,
            OpeningCap::Remaining(remaining) => left_in_slot.min(remaining),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn time(day: i32, minute: i32) -> MoscowOpeningMinute {
        MoscowOpeningMinute::new(day, minute).unwrap()
    }

    #[test]
    fn enot_opening_slots_keep_moscow_minutes_and_local_day() {
        let late = PaidOpeningPolicy::new(true, 3, 2, "23:50").unwrap();
        let midnight = PaidOpeningPolicy::new(true, 3, 1, "00:00").unwrap();
        let cap = OpeningCap::Unlimited;
        assert_eq!(
            late.first_slot_at_or_after(100, time(100, 1429), cap),
            Ok(Some(time(100, 1430)))
        );
        assert_eq!(
            late.first_slot_at_or_after(100, time(100, 1430), cap),
            Ok(Some(time(100, 1430)))
        );
        assert_eq!(
            late.first_slot_at_or_after(100, time(100, 1431), cap),
            Ok(Some(time(102, 1430)))
        );
        assert_eq!(
            midnight.first_slot_at_or_after(100, time(100, 1439), cap),
            Ok(Some(time(101, 0)))
        );
        assert_eq!(
            late.first_slot_at_or_after(i32::MAX, time(i32::MAX, 1439), cap),
            Err(AuthorError::Invalid)
        );
    }

    #[test]
    fn enot_opening_budget_is_bounded_and_debits_only_verified_count() {
        let enabled = PaidOpeningPolicy::new(true, 3, 1, "12:01").unwrap();
        let disabled = PaidOpeningPolicy::new(false, 3, 1, "12:01").unwrap();
        let cap = OpeningCap::from_setting(2).unwrap();
        assert_eq!(disabled.new_opening_budget(0, cap), 0);
        assert_eq!(enabled.new_opening_budget(0, cap), 2);
        assert_eq!(cap.after_verified_openings(0), Ok(cap));
        let one = cap.after_verified_openings(1).unwrap();
        assert_eq!(enabled.new_opening_budget(1, one), 1);
        let exhausted = one.after_verified_openings(1).unwrap();
        assert_eq!(
            enabled.first_slot_at_or_after(1, time(1, 0), exhausted),
            Ok(None)
        );
        assert_eq!(enabled.new_opening_budget(3, OpeningCap::Unlimited), 0);
        assert_eq!(cap.after_verified_openings(3), Err(AuthorError::Conflict));
        assert_eq!(
            OpeningCap::Unlimited.after_verified_openings(3),
            Ok(OpeningCap::Unlimited)
        );
    }

    #[test]
    fn opening_caps_preserve_maximum_settings_and_unlimited_sentinel() {
        let max = u32::try_from(i32::MAX).unwrap();
        assert_eq!(OpeningCap::from_setting(-1), Ok(OpeningCap::Unlimited));
        assert_eq!(
            OpeningCap::from_setting(i32::MIN),
            Err(AuthorError::Invalid)
        );
        let cap = OpeningCap::from_setting(i32::MAX).unwrap();
        assert_eq!(cap, OpeningCap::Remaining(max));
        assert_eq!(
            cap.after_verified_openings(max),
            Ok(OpeningCap::Remaining(0))
        );
        assert_eq!(
            cap.after_verified_openings(max + 1),
            Err(AuthorError::Conflict)
        );
        let policy = PaidOpeningPolicy::new(true, i32::MAX, 1, "12:01").unwrap();
        assert_eq!(policy.new_opening_budget(0, cap), max);
    }

    #[test]
    fn enot_opening_policy_rejects_bad_inputs() {
        for args in [(0, 1, "12:00"), (1, 0, "12:00"), (1, 1, "24:00")] {
            assert_eq!(
                PaidOpeningPolicy::new(true, args.0, args.1, args.2),
                Err(AuthorError::Invalid)
            );
        }
        assert_eq!(OpeningCap::from_setting(-2), Err(AuthorError::Invalid));
        assert_eq!(MoscowOpeningMinute::new(1, -1), Err(AuthorError::Invalid));
    }
}
