//! A day rank is rendered only from the live authorized projection.
use super::{cards::book_cards, Observer, PublicBookCard};
use std::collections::HashSet;
use tor_contracts::exposure::{ExposureSurface, ObservationIssuer};

pub(crate) fn section(
    books: &[PublicBookCard],
    covers: &HashSet<u64>,
    issuer: Option<&dyn ObservationIssuer>,
) -> String {
    if books.is_empty() {
        return String::new();
    }
    let observer: Observer<'_> = issuer.map(|issuer| (issuer, ExposureSurface::Home));
    format!(
        "<section class=\"section home-day-section\" aria-labelledby=\"home-day\"><div class=\"container\"><div class=\"home-section-header-row\"><header class=\"ui-section-header\"><h2 id=\"home-day\" class=\"ui-section-header__title\">Топ дня</h2><p>По подтверждённым завершениям бесплатных глав за последние 24 завершённых часа.</p></header></div>{}</div></section>",
        book_cards(books, true, "Популярные книги за сутки", covers, observer)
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
