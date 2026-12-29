//! Admitted guest-reading policy editor, not reader authority.
//! General scope is automatic after the verified database transition.
//! Reader enforcement never depends on this capability.
use std::{env, time::Duration};
use tor_books::repositories::{postgres::PgAuthoring, PgCatalog};

#[derive(Clone, Copy)]
pub struct GuestReadingPilot {
    // None represents the admitted general scope; Some is the old pilot.
    book_id: Option<i64>,
}

fn parse(raw: Option<&str>) -> Result<Option<i64>, &'static str> {
    match raw {
        None | Some("0") => Ok(None),
        Some(value) => value
            .parse::<i64>()
            .ok()
            .filter(|id| *id > 0 && id.to_string() == value)
            .map(Some)
            .ok_or("TOR_GUEST_READING_PILOT_BOOK_ID requires 0 or a canonical positive book ID"),
    }
}

pub fn requested() -> Result<Option<i64>, &'static str> {
    match env::var("TOR_GUEST_READING_PILOT_BOOK_ID") {
        Ok(value) => parse(Some(&value)),
        Err(env::VarError::NotPresent) => parse(None),
        Err(_) => Err("Invalid TOR_GUEST_READING_PILOT_BOOK_ID"),
    }
}

impl GuestReadingPilot {
    /// Called only from authenticated startup after the verified source and
    /// worker preparation barriers. No request can create the extension.
    /// The caller's operational approval must separately cover edge, TTL,
    /// compatible binaries and the root rollback interlock.
    pub async fn prepare(
        catalog: &PgCatalog,
        book_id: i64,
        runtime_ready: bool,
    ) -> Result<Self, &'static str> {
        if book_id <= 0 || !runtime_ready {
            return Err("Guest reading pilot requires verified runtime and positive book ID");
        }
        // Keep the existing global SQL fence until the separate operational
        // change. Merely configuring the pilot cannot lift it.
        let authoring = PgAuthoring::new(catalog.pool());
        let ready = tokio::time::timeout(
            Duration::from_secs(4),
            authoring.probe_guest_reading_pilot(book_id),
        )
        .await;
        if !matches!(ready, Ok(Ok(true))) {
            return Err("Guest reading pilot requires reviewed schema and eligible public book");
        }
        Ok(Self {
            book_id: Some(book_id),
        })
    }

    /// Absent general scope preserves the existing closed/pilot behavior.
    /// An installed but invalid scope, or unavailable verified runtime,
    /// refuses startup instead of starting an incompatible reader.
    pub async fn prepare_general(
        catalog: &PgCatalog,
        runtime_ready: bool,
    ) -> Result<Option<Self>, &'static str> {
        let authoring = PgAuthoring::new(catalog.pool());
        let scope = tokio::time::timeout(
            Duration::from_secs(4),
            authoring.probe_guest_reading_general_scope(),
        )
        .await;
        match scope {
            Ok(Ok(None)) => Ok(None),
            Ok(Ok(Some(true))) if runtime_ready => Ok(Some(Self { book_id: None })),
            _ => Err("Guest reading general scope requires reviewed schema and verified runtime"),
        }
    }

    pub(crate) fn allows(self, book_id: i64) -> bool {
        book_id > 0 && self.book_id.is_none_or(|selected| selected == book_id)
    }

    pub(crate) fn allows_creation(self) -> bool {
        self.book_id.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_canonical_positive_identity_or_off() {
        assert_eq!(parse(None), Ok(None));
        assert_eq!(parse(Some("0")), Ok(None));
        assert_eq!(parse(Some("42")), Ok(Some(42)));
        for value in ["", "-1", "+1", "01", " 1", "9223372036854775808"] {
            assert!(parse(Some(value)).is_err());
        }
        let pilot = GuestReadingPilot { book_id: Some(42) };
        assert!(pilot.allows(42));
        assert!(!pilot.allows(41));
        assert!(!pilot.allows_creation());
        let general = GuestReadingPilot { book_id: None };
        assert!(general.allows(42));
        assert!(general.allows(41));
        assert!(!general.allows(0));
        assert!(general.allows_creation());
    }
}
