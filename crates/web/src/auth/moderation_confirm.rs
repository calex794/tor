//! Explicit final intent for moderation actions, without an intermediate page.
//! Routine forms carry a final intent; destructive forms require a native
//! confirmation checkbox. Live role, CSRF, revision and audit remain server-side.
use axum::http::StatusCode;

pub(super) fn require_confirmation(value: Option<&str>) -> Result<(), StatusCode> {
    match value {
        Some("yes") => Ok(()),
        _ => Err(StatusCode::BAD_REQUEST),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_explicit_final_intent_is_accepted() {
        assert_eq!(require_confirmation(Some("yes")), Ok(()));
        for value in [None, Some(""), Some("false"), Some("true"), Some("1")] {
            assert_eq!(require_confirmation(value), Err(StatusCode::BAD_REQUEST));
        }
    }
}
