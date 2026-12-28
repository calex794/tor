//! Reuse B's canonical keys without inventing aliases or losing unknown labels.
use std::collections::HashSet;
use tor_books::services::authoring::normalize_taxonomy_label;

/// Keep the first source spelling for review. Unsupported labels stay visible
/// for manual correction; the normal creation validator is still authoritative.
pub(super) fn distinct_candidates(candidates: Vec<String>) -> Vec<String> {
    let mut keys = HashSet::new();
    candidates
        .into_iter()
        .filter(|label| {
            let key = normalize_taxonomy_label(label).unwrap_or_else(|_| label.clone());
            keys.insert(key)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use tor_books::services::authoring::{
        new_book_with_taxonomy, with_book_description, TaxonomyFields,
    };
    use tor_ingest::services::book_metadata::{parse_rulate_card, RulateBookRef};

    #[test]
    fn duplicate_keys_collapse_but_unknown_and_comma_labels_remain_visible() {
        let labels = distinct_candidates(
            [
                "Фэнтези",
                " ФЭНТЕЗИ ",
                "Marvel / SCP",
                "marvel / scp",
                "тег, два",
            ]
            .into_iter()
            .map(str::to_owned)
            .collect(),
        );
        assert_eq!(labels, vec!["Фэнтези", "Marvel / SCP", "тег, два"]);
    }

    #[test]
    fn rulate_fixture_metadata_passes_native_book_validation_without_losing_tags() {
        let book_ref = RulateBookRef::parse("https://tl.rulate.ru/book/123456").unwrap();
        let data = parse_rulate_card(
            book_ref,
            include_str!("../../../../ingest/tests/fixtures/rulate_book_metadata.html"),
        )
        .unwrap();
        let genres = distinct_candidates(data.genre_candidates).join(", ");
        let tags = distinct_candidates(data.tag_candidates).join(", ");
        let fandoms = distinct_candidates(data.fandom_candidates).join(", ");
        let book = new_book_with_taxonomy(
            &data.translation_url,
            "ru",
            &data.title,
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            "",
            &genres,
            TaxonomyFields {
                tags: &tags,
                fandoms: &fandoms,
            },
        )
        .unwrap();
        let book = with_book_description(book, data.description.as_deref().unwrap()).unwrap();
        assert_eq!(book.genres.len(), 2);
        assert_eq!(book.tags.len(), 13);
        assert_eq!(book.tags.last().map(String::as_str), Some("тег 13"));
        assert_eq!(book.fandoms.len(), 3);
        assert!(book.author_name.is_empty());
        assert!(!book.description.contains("Реклама"));
        assert!(book.description.contains("\n\n"));
    }
}
