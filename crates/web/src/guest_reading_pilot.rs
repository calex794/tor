//! Operator-admitted single existing-book policy editor, not reader authority.
//! Default off. Reader enforcement never depends on this capability.
use std::{env, time::Duration};
use tor_books::repositories::PgCatalog;

#[derive(Clone, Copy)]
pub struct GuestReadingPilot {
    book_id: i64,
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
        let pool = catalog.pool();
        let ready = tokio::time::timeout(
            Duration::from_secs(4),
            sqlx::query_scalar::<_, bool>(
                "SELECT NOT EXISTS (
                     SELECT 1 FROM pg_catalog.pg_constraint
                     WHERE conrelid='public.books'::regclass
                       AND conname='books_guest_read_rollout_closed'
                 ) AND EXISTS (
                     SELECT 1 FROM books
                     WHERE id=$1 AND visibility='public' AND visibility_status='active'
                       AND access_level='basic' AND NOT admin_hold AND NOT is_deleted
                       AND lifecycle_status NOT IN ('pending_deletion','ordinary_deleted')
                 )",
            )
            .bind(book_id)
            .fetch_one(&pool),
        )
        .await;
        if !matches!(ready, Ok(Ok(true))) {
            return Err("Guest reading pilot requires reviewed schema and eligible public book");
        }
        Ok(Self { book_id })
    }

    pub(crate) fn allows(self, book_id: i64) -> bool {
        self.book_id == book_id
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
        let pilot = GuestReadingPilot { book_id: 42 };
        assert!(pilot.allows(42));
        assert!(!pilot.allows(41));
    }
}
