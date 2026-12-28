//! Canonical label validation shared by creation, editing and metadata preview.
use super::AuthorError;

/// Import candidates may exceed the saved limit; saving a book may not.
pub const MAX_BOOK_TAXONOMY_TERMS: usize = 16;
pub const MAX_BOOK_TAXONOMY_LABEL_CHARS: usize = 200;
pub const MAX_BOOK_TAXONOMY_INPUT_CHARS: usize =
    MAX_BOOK_TAXONOMY_TERMS * (MAX_BOOK_TAXONOMY_LABEL_CHARS + 2);

/// No guessed aliases. A canonical key is case- and whitespace-normalized.
pub fn normalize_taxonomy_label(raw: &str) -> Result<String, AuthorError> {
    if raw.contains(',') || raw.chars().any(char::is_control) {
        return Err(AuthorError::Invalid);
    }
    let clean = raw
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    if clean.is_empty() || clean.chars().count() > MAX_BOOK_TAXONOMY_LABEL_CHARS {
        return Err(AuthorError::Invalid);
    }
    Ok(clean)
}

pub(super) fn normalize_taxonomy_labels(raw: &str) -> Result<Vec<String>, AuthorError> {
    if raw.chars().count() > MAX_BOOK_TAXONOMY_INPUT_CHARS {
        return Err(AuthorError::Invalid);
    }
    if raw.trim().is_empty() {
        return Ok(Vec::new());
    }
    let mut labels = Vec::new();
    for value in raw.split(',') {
        let clean = normalize_taxonomy_label(value)?;
        if !labels.contains(&clean) {
            labels.push(clean);
        }
        if labels.len() > MAX_BOOK_TAXONOMY_TERMS {
            return Err(AuthorError::Invalid);
        }
    }
    Ok(labels)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::authoring::{
        new_book_with_taxonomy, normalize_discovery_fields, DiscoveryFields, TaxonomyFields,
    };

    const KEY: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

    #[test]
    fn expanded_taxonomy_preserves_rulate_labels_and_refuses_overflow() {
        let labels = (0..MAX_BOOK_TAXONOMY_TERMS)
            .map(|index| format!("тег {index}"))
            .collect::<Vec<_>>();
        let raw = labels.join(", ");
        let fandom = "Marvel Comics / Marvel Universe / Вселенная Марвел";
        let book = new_book_with_taxonomy(
            "source:expanded",
            "ru",
            "Книга",
            KEY,
            "",
            &raw,
            TaxonomyFields {
                tags: &raw,
                fandoms: fandom,
            },
        )
        .unwrap();
        assert_eq!(book.genres, labels);
        assert_eq!(book.tags, labels);
        assert_eq!(book.fandoms, vec![fandom.to_lowercase()]);
        let edited = normalize_discovery_fields(DiscoveryFields {
            author_name: "",
            genres: &raw,
            tags: &raw,
            fandoms: &raw,
        })
        .unwrap();
        assert_eq!(edited.genres, labels);
        assert_eq!(edited.tags, labels);
        assert_eq!(edited.fandoms, labels);
        assert_eq!(
            normalize_taxonomy_labels(&format!("{raw}, ТЕГ 0")).unwrap(),
            labels
        );
        assert!(normalize_taxonomy_labels(&format!("{raw}, excess")).is_err());
        assert!(normalize_taxonomy_labels(&"я".repeat(MAX_BOOK_TAXONOMY_LABEL_CHARS)).is_ok());
        assert!(normalize_taxonomy_labels(&"я".repeat(MAX_BOOK_TAXONOMY_LABEL_CHARS + 1)).is_err());
        let oversized = format!("a{}", " ".repeat(MAX_BOOK_TAXONOMY_INPUT_CHARS));
        assert!(normalize_taxonomy_labels(&oversized).is_err());
    }

    #[test]
    fn canonical_labels_reject_delimiters_and_preserve_fandom_alias_text() {
        assert_eq!(
            normalize_taxonomy_label("  Marvel  /  Вселенная Марвел  ").unwrap(),
            "marvel / вселенная марвел"
        );
        assert!(normalize_taxonomy_label("тег, второй").is_err());
        assert!(normalize_taxonomy_label("тег\nвторой").is_err());
    }
}
