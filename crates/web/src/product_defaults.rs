//! Default-on product surfaces, with a compatible explicit emergency stop.
//! Do not use this helper for external providers, billing or data authority.
use std::env::VarError;

pub(crate) fn enabled(name: &str) -> bool {
    from_setting(std::env::var(name).as_deref())
}

fn from_setting(value: Result<&str, &VarError>) -> bool {
    matches!(value, Ok("1") | Err(VarError::NotPresent))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn product_surfaces_need_no_opt_in_and_explicit_stop_fails_closed() {
        assert!(from_setting(Err(&VarError::NotPresent)));
        assert!(from_setting(Ok("1")));
        for value in ["0", "", "true", "unexpected"] {
            assert!(!from_setting(Ok(value)));
        }
        assert!(!from_setting(Err(&VarError::NotUnicode("invalid".into()))));
    }
}
