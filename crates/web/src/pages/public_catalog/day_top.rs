//! Optional day and discovery shelves render only live authorized cards.
use super::{cards::book_cards, Observer, PublicBookCard};
use std::collections::HashSet;
use tor_contracts::exposure::{ExposureSurface, ObservationIssuer};

pub(crate) fn section(
    books: &[PublicBookCard],
    covers: &HashSet<u64>,
    issuer: Option<&dyn ObservationIssuer>,
) -> String {
    render(books, covers, issuer, Shelf::Day)
}

pub(crate) fn discovery_section(
    books: &[PublicBookCard],
    covers: &HashSet<u64>,
    issuer: Option<&dyn ObservationIssuer>,
) -> String {
    render(books, covers, issuer, Shelf::Discovery)
}

enum Shelf {
    Day,
    Discovery,
}

fn render(
    books: &[PublicBookCard],
    covers: &HashSet<u64>,
    issuer: Option<&dyn ObservationIssuer>,
    shelf: Shelf,
) -> String {
    if books.is_empty() {
        return String::new();
    }
    let (id, heading, explanation, label) = match shelf {
        Shelf::Day => (
            "day",
            "Топ дня",
            "По подтверждённым завершениям бесплатных глав за последние 24 завершённых часа.",
            "Популярные книги за сутки",
        ),
        Shelf::Discovery => (
            "discovery",
            "Откройте для себя",
            "По вашим интересам: книги с малым числом подтверждённых просмотров карточек за последние 24 завершённых часа.",
            "Книги по вашим интересам",
        ),
    };
    let observer: Observer<'_> = issuer.map(|issuer| (issuer, ExposureSurface::Home));
    format!(
        "<section class=\"section home-{id}-section\" aria-labelledby=\"home-{id}\"><div class=\"container\"><div class=\"home-section-header-row\"><header class=\"ui-section-header\"><h2 id=\"home-{id}\" class=\"ui-section-header__title\">{heading}</h2><p>{explanation}</p></header></div>{}</div></section>",
        book_cards(books, true, label, covers, observer)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book(id: u64, title: &str) -> PublicBookCard {
        PublicBookCard {
            id,
            title: title.into(),
            language: "ru".into(),
            author_name: None,
            genres: Vec::new(),
        }
    }

    #[test]
    fn empty_rank_does_not_invent_popularity() {
        assert!(section(&[], &HashSet::new(), None).is_empty());
    }

    #[test]
    fn discovery_is_organic_escaped_and_absent_without_cards() {
        assert!(discovery_section(&[], &HashSet::new(), None).is_empty());
        let html = discovery_section(
            &[book(7, "<script>unsafe</script>")],
            &HashSet::new(),
            None,
        );
        assert!(html.contains("Откройте для себя"));
        assert!(html.contains("home-discovery-section"));
        assert!(html.contains("&lt;script&gt;unsafe&lt;/script&gt;"));
        assert!(!html.contains("<script>"));
        assert!(!html.contains("Топ дня"));
        assert!(!html.contains("data-editorial-campaign"));
    }

    #[test]
    fn rank_order_and_escaping_survive_native_shelf_rendering() {
        let html = section(
            &[book(7, "<script>unsafe</script>"), book(9, "Second")],
            &HashSet::from([9]),
            None,
        );
        assert!(html.contains("Топ дня"));
        assert!(html.contains("&lt;script&gt;unsafe&lt;/script&gt;"));
        assert!(!html.contains("<script>"));
        assert!(html.find("/books/7").unwrap() < html.find("/books/9").unwrap());
        assert!(html.contains("/covers/9/card.webp"));
        assert!(!html.contains("/covers/7/"));
        assert!(!html.contains("data-editorial-campaign"));
    }
}
