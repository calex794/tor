//! PC presentation at the HTML boundary. Existing integer amounts are unchanged.
//! One displayed PC is 100 existing minor units; this is not a funding FX rule.
use tor_books::services::{authoring::AuthorError, chapter_price_defaults::parse_override};

pub(crate) fn amount(minor: i64) -> String {
    let magnitude = minor.unsigned_abs();
    let sign = if minor < 0 { "-" } else { "" };
    if magnitude.is_multiple_of(100) {
        format!("{sign}{}", magnitude / 100)
    } else {
        format!("{sign}{},{:02}", magnitude / 100, magnitude % 100)
    }
}

pub(crate) fn parse_pc(raw: &str) -> Result<i64, AuthorError> {
    let raw = raw.trim();
    if raw.len() > 20 {
        return Err(AuthorError::Invalid);
    }
    let mut parts = raw.split(['.', ',']);
    let whole = parts.next().unwrap_or("");
    if whole.is_empty() || !whole.bytes().all(|b| b.is_ascii_digit()) {
        return Err(AuthorError::Invalid);
    }
    let whole: i64 = whole.parse().map_err(|_| AuthorError::Invalid)?;
    let fraction = match parts.next() {
        None => 0,
        Some(part) if (1..=2).contains(&part.len()) && part.bytes().all(|b| b.is_ascii_digit()) => {
            let value: i64 = part.parse().map_err(|_| AuthorError::Invalid)?;
            if part.len() == 1 {
                value * 10
            } else {
                value
            }
        }
        Some(_) => return Err(AuthorError::Invalid),
    };
    if parts.next().is_some() {
        return Err(AuthorError::Invalid);
    }
    whole
        .checked_mul(100)
        .and_then(|value| value.checked_add(fraction))
        .ok_or(AuthorError::Invalid)
}

/// Retain old clients' exact integer-unit contract and never accept two prices.
pub(crate) fn optional_override(
    legacy: Option<&str>,
    pc: Option<&str>,
) -> Result<Option<i64>, AuthorError> {
    match (legacy, pc) {
        (Some(_), Some(_)) => Err(AuthorError::Invalid),
        (None, Some(value)) if value.trim().is_empty() => Ok(None),
        (None, Some(value)) => parse_pc(value).map(Some),
        (value, None) => parse_override(value.unwrap_or("")),
    }
}

pub(crate) fn explicit_chapter(
    legacy: Option<i64>,
    pc: Option<&str>,
) -> Result<Option<i64>, AuthorError> {
    match (legacy, pc) {
        (Some(_), Some(_)) => Err(AuthorError::Invalid),
        (None, Some(value)) => parse_pc(value).map(Some),
        (value, None) => Ok(value),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_pc_round_trip_and_legacy_compatibility() {
        for minor in [0, 1, 10, 99, 100, 125, 500, i64::MAX] {
            assert_eq!(parse_pc(&amount(minor)), Ok(minor));
        }
        assert_eq!(amount(500), "5");
        assert_eq!(amount(125), "1,25");
        assert_eq!(parse_pc("1.2"), Ok(120));
        assert_eq!(parse_pc("1,2"), Ok(120));
        assert_eq!(optional_override(None, Some("")), Ok(None));
        assert_eq!(optional_override(None, Some("0")), Ok(Some(0)));
        assert_eq!(optional_override(Some("125"), None), Ok(Some(125)));
        assert_eq!(optional_override(None, Some("1,25")), Ok(Some(125)));
        assert!(optional_override(Some("125"), Some("1,25")).is_err());
        assert_eq!(explicit_chapter(None, Some("8")), Ok(Some(800)));
        assert_eq!(explicit_chapter(Some(800), None), Ok(Some(800)));
        assert!(explicit_chapter(Some(800), Some("8")).is_err());
        for raw in [
            "",
            "-1",
            "+1",
            "1e2",
            "1.",
            ".5",
            "1,001",
            "1.2,3",
            "92233720368547758.08",
        ] {
            assert!(parse_pc(raw).is_err(), "{raw}");
        }
    }
}
