use super::{escape_html, PublicBookCard};
use crate::pages::book_card_parts::{mini_cover, mini_home_cover};
use std::{collections::HashSet, fmt::Write};
use tor_search::domain::seo_urls::BookUrl;

const HOME_SHELF_SIZE: usize = 12;
const EMPTY_BOOK: &str = r#"<div class="home-empty-book" aria-hidden="true"><div class="home-empty-cover"></div><div class="home-empty-copy"><span></span><span></span></div></div>"#;

/// NEwBOO BookCard layout, with real PostgreSQL-backed author and genre metadata.
pub(super) fn book_cards(
    books: &[PublicBookCard],
    shelf: bool,
    shelf_label: &str,
    covers: &HashSet<u64>,
    observer: super::Observer<'_>,
) -> String {
    render_cards(books, shelf, shelf_label, covers, observer, false, 0)
}

/// Only the two designated HOME shelves pad their unused visual slots.
/// Placeholders never enter the book model, metadata or observation pipeline.
pub(super) fn padded_home_cards(
    books: &[PublicBookCard],
    shelf_label: &str,
    covers: &HashSet<u64>,
    observer: super::Observer<'_>,
) -> String {
    render_cards(
        books,
        true,
        shelf_label,
        covers,
        observer,
        false,
        HOME_SHELF_SIZE,
    )
}

pub(super) fn catalog_cards(
    books: &[PublicBookCard],
    covers: &HashSet<u64>,
    observer: super::Observer<'_>,
) -> String {
    render_cards(books, false, "", covers, observer, true, 0)
}

fn render_cards(
    books: &[PublicBookCard],
    shelf: bool,
    shelf_label: &str,
    covers: &HashSet<u64>,
    observer: super::Observer<'_>,
    catalog: bool,
    pad_to: usize,
) -> String {
    if books.is_empty() && pad_to == 0 {
        return "<div class=\"ui-empty-state\"><h3 class=\"ui-empty-state__title\">Каталог пока наполняется</h3><p class=\"ui-empty-state__text\">В каталоге пока нет опубликованных книг.</p></div>".to_owned();
    }
    let real_count = if pad_to == 0 {
        0
    } else {
        books
            .iter()
            .filter(|book| BookUrl::from_id(book.id).is_some())
            .count()
    };
    let padding = pad_to.saturating_sub(real_count);
    let mut html = if pad_to > 0 && real_count == 0 {
        String::from(
            r#"<p class="visually-hidden">Пока нет доступных книг.</p><div class="home-shelf__track home-padded-track" aria-hidden="true">"#,
        )
    } else if shelf {
        let padded = if padding > 0 {
            " home-padded-track"
        } else {
            ""
        };
        format!(
            "<div class=\"home-shelf__track{padded}\" tabindex=\"0\" aria-label=\"{}\">",
            escape_html(shelf_label)
        )
    } else {
        String::from("<div class=\"catalog-grid\">")
    };
    for book in books {
        let Some(url) = BookUrl::from_id(book.id) else {
            continue;
        };
        let href = url.path();
        let title = escape_html(&book.title);
        let mut details = String::new();
        // The catalog standard uses authorized genres instead of the original author.
        // Leave the home shelves' existing metadata contract unchanged.
        if catalog {
            let genres = book
                .genres
                .iter()
                .filter(|genre| !genre.trim().is_empty())
                .take(3)
                .map(|genre| escape_html(genre))
                .collect::<Vec<_>>()
                .join(" · ");
            if !genres.is_empty() {
                write!(
                    details,
                    r#"<div class="book-mini-card__meta">{genres}</div>"#
                )
                .expect("format genres");
            }
        } else if let Some(author) = book
            .author_name
            .as_deref()
            .filter(|name| !name.trim().is_empty())
        {
            write!(
                details,
                "<div class=\"book-mini-card__meta\">{}</div>",
                escape_html(author),
            )
            .expect("format String");
        }
        let variant = if shelf {
            "book-mini-card--shelf"
        } else {
            "book-mini-card--compact"
        };
        let cover = if shelf {
            mini_home_cover(book.id, covers.contains(&book.id))
        } else {
            mini_cover(book.id, covers.contains(&book.id))
        };
        let observation = observer
            .and_then(|(issuer, surface)| {
                let book_id = i64::try_from(book.id).ok()?;
                Some(crate::flow_exposure::attributes(
                    Some(issuer),
                    tor_contracts::exposure::CardObservation {
                        book_id,
                        surface,
                        editorial: None,
                    },
                ))
            })
            .unwrap_or_default();
        write!(
            html,
            "<article class=\"book-mini-card {variant}\"{observation}><a data-flow-link class=\"book-mini-card__link\" href=\"{href}\" aria-label=\"{title}\">{cover}<div class=\"book-mini-card__body\"><h3 class=\"book-mini-card__title\" title=\"{title}\">{title}</h3>{details}</div></a></article>",
        )
        .expect("format String");
    }
    for _ in 0..padding {
        html.push_str(EMPTY_BOOK);
    }
    html.push_str("</div>");
    html
}

#[cfg(test)]
mod tests {
    use super::*;
    use tor_contracts::exposure::{CardObservation, ExposureSurface, ObservationIssuer};

    struct ProofIssuer;

    impl ObservationIssuer for ProofIssuer {
        fn issue(&self, card: CardObservation) -> Option<String> {
            assert_eq!(card.surface, ExposureSurface::Home);
            assert!(card.book_id > 0);
            // Match the real token shape; invalid proofs are intentionally filtered.
            Some(format!("{:043}", card.book_id))
        }
    }

    fn books(count: usize) -> Vec<PublicBookCard> {
        (1..=count)
            .map(|id| PublicBookCard {
                id: id as u64,
                title: format!("Real {id}"),
                language: "ru".into(),
                author_name: None,
                genres: Vec::new(),
            })
            .collect()
    }

    #[test]
    fn placeholders_are_replaced_one_for_one_without_fake_observations() {
        for count in [0, 1, 3, 11, 12] {
            let cards = padded_home_cards(
                &books(count),
                "Новинки",
                &HashSet::new(),
                Some((&ProofIssuer, ExposureSurface::Home)),
            );
            assert_eq!(
                cards.matches("class=\"home-empty-book\"").count(),
                12 - count
            );
            assert_eq!(cards.matches("href=\"/books/").count(), count);
            assert_eq!(cards.matches("data-flow-proof=").count(), count);
            assert_eq!(cards.contains("tabindex="), count > 0);
            assert_eq!(cards.contains("home-padded-track"), count < 12);
            if let Some(first_placeholder) = cards.find(EMPTY_BOOK) {
                let tail = &cards[first_placeholder..];
                assert!(!tail.contains("href="));
                assert!(!tail.contains("data-flow"));
                assert!(!tail.contains("<img"));
                assert!(!tail.contains("tabindex="));
            }
        }
    }

    #[test]
    fn invalid_identity_cannot_consume_a_visual_slot() {
        let mut cards = books(1);
        cards[0].id = 0;
        let html = padded_home_cards(&cards, "Новинки", &HashSet::new(), None);
        assert_eq!(html.matches("class=\"home-empty-book\"").count(), 12);
        assert!(!html.contains("href=\"/books/"));
    }

    #[test]
    fn other_shelves_and_catalog_are_not_padded() {
        let rows = books(1);
        assert!(!book_cards(&rows, true, "Жанр", &HashSet::new(), None).contains(EMPTY_BOOK));
        assert!(!catalog_cards(&rows, &HashSet::new(), None).contains(EMPTY_BOOK));
    }
}
