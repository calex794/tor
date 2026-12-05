//! ENOT #1467: suggested price for a new paid chapter. Never a purchase or entitlement.
use super::authoring::AuthorError;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AuthorChapterPrice {
    pub price_minor: i64,
    pub revision: i64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BookChapterPrice {
    pub override_minor: Option<i64>,
    pub author_minor: i64,
    pub revision: i64,
}

impl BookChapterPrice {
    pub fn effective_minor(self) -> i64 {
        self.override_minor.unwrap_or(self.author_minor)
    }
}

/// Blank means inherit at book scope; zero is an explicit opt-out.
pub fn parse_override(value: &str) -> Result<Option<i64>, AuthorError> {
    let value = value.trim();
    if value.is_empty() {
        return Ok(None);
    }
    if value.len() > 19 || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(AuthorError::Invalid);
    }
    let amount = value.parse::<i64>().map_err(|_| AuthorError::Invalid)?;
    Ok(Some(amount))
}

pub fn validate_override(value: Option<i64>) -> Result<(), AuthorError> {
    if value.is_some_and(|price| price < 0) {
        return Err(AuthorError::Invalid);
    }
    Ok(())
}

/// A paid-default choice uses the amount shown in the submitted form, so
/// changing defaults elsewhere cannot silently reprice an open form or its
/// replay. This amount is author-selected like any explicit chapter price.
pub fn selected_price(
    access: &str,
    custom: Option<i64>,
    displayed: Option<i64>,
) -> Result<(&str, i64), AuthorError> {
    if access == "paid_default" {
        if custom.unwrap_or(0) != 0 {
            return Err(AuthorError::Invalid);
        }
        let price = displayed
            .filter(|&value| value > 0)
            .ok_or(AuthorError::Invalid)?;
        return Ok(("paid", price));
    }
    Ok((access, custom.unwrap_or(0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enot_price_inheritance_and_integer_validation() {
        let inherited = BookChapterPrice {
            author_minor: 125,
            ..BookChapterPrice::default()
        };
        assert_eq!(inherited.effective_minor(), 125);
        assert_eq!(
            BookChapterPrice {
                override_minor: Some(0),
                ..inherited
            }
            .effective_minor(),
            0
        );
        assert_eq!(
            BookChapterPrice {
                override_minor: Some(240),
                ..inherited
            }
            .effective_minor(),
            240
        );
        assert_eq!(selected_price("free", Some(0), Some(125)), Ok(("free", 0)));
        assert_eq!(
            selected_price("paid", Some(240), Some(125)),
            Ok(("paid", 240))
        );
        assert_eq!(
            selected_price("paid_default", Some(0), Some(125)),
            Ok(("paid", 125))
        );
        assert_eq!(
            selected_price("paid_default", Some(240), Some(125)),
            Err(AuthorError::Invalid)
        );
        assert_eq!(
            selected_price("paid_default", None, None),
            Err(AuthorError::Invalid)
        );
        assert_eq!(parse_override(""), Ok(None));
        assert_eq!(parse_override("0"), Ok(Some(0)));
        assert_eq!(parse_override("123"), Ok(Some(123)));
        assert_eq!(validate_override(Some(-1)), Err(AuthorError::Invalid));
        for value in ["-1", "+1", "1.25", "1e2", "9223372036854775808"] {
            assert_eq!(parse_override(value), Err(AuthorError::Invalid));
        }
    }
}
