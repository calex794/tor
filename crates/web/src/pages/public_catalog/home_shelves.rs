//! Home-only chapter updates and optional book shelves.
use super::{book_cards, escape_html, Observer, PublicBookCard};
use crate::pages::book_card_parts;
use std::{collections::HashSet, fmt::Write};
use tor_contracts::exposure::{ExposureSurface, ObservationIssuer};

pub(super) const EMPTY_LATEST: &str =
    r#"<p class="ui-empty-state">Других подходящих новинок пока нет.</p>"#;
const EMPTY_BOOK: &str = r#"<div class="home-empty-book"><div class="home-empty-cover"></div><div class="home-empty-copy"><span></span><span></span></div></div>"#;

fn empty_book_track() -> String {
    format!(
        r#"<p class="visually-hidden">Пока нет доступных книг.</p><div class="home-empty-track" aria-hidden="true">{}</div>"#,
        EMPTY_BOOK.repeat(12)
    )
}

/// Decorative empty-state only: no BookId, image, anchor, focus target or
/// observation. The caller must establish that real homepage candidates are
/// absent, not merely that the newest shelf lost the allocation contest.
pub(crate) fn empty_home_shelves(html: String) -> String {
    if !html.contains(EMPTY_LATEST) {
        return html;
    }
    let track = empty_book_track();
    let rising = rising_markup(&track);
    html.replacen(EMPTY_LATEST, &track, 1).replacen(
        r#"<div data-tor-home-block="rising"></div>"#,
        &format!(r#"<div data-tor-home-block="rising">{rising}</div>"#),
        1,
    )
}

pub(super) fn recent_release_section(
    books: &[PublicBookCard],
    covers: &HashSet<u64>,
    observer: Observer<'_>,
) -> String {
    if books.is_empty() {
        return String::new();
    }
    let mut html = String::from(
        r#"<section class="section home-release-section" aria-labelledby="home-releases"><div class="container"><div class="home-section-header-row"><header class="ui-section-header"><h2 id="home-releases" class="ui-section-header__title">Обновились</h2></header></div><div class="home-v10-update-list">"#,
    );
    for book in books {
        let Ok(id) = i64::try_from(book.id) else {
            continue;
        };
        let title = escape_html(&book.title);
        let cover = book_card_parts::mini_home_cover(book.id, covers.contains(&book.id));
        let observation = observer
            .map(|(issuer, surface)| {
                crate::flow_exposure::attributes(
                    Some(issuer),
                    tor_contracts::exposure::CardObservation {
                        book_id: id,
                        surface,
                        editorial: None,
                    },
                )
            })
            .unwrap_or_default();
        write!(
            html,
            r#"<article class="home-v10-update-row" data-home-update-id="{id}"{observation}><a class="home-update-book" data-flow-link href="/books/{id}" aria-label="{title}"><span class="home-update-cover">{cover}</span><strong class="home-update-title">{title}</strong></a><div class="home-update-copy"><!--HOME_RELEASE_DETAIL:{id}--></div></article>"#,
        )
        .expect("write release row");
    }
    html.push_str("</div></div></section>");
    html
}

pub(super) fn rising_section(
    books: &[PublicBookCard],
    covers: &HashSet<u64>,
    observer: Observer<'_>,
) -> String {
    if books.is_empty() {
        return String::new();
    }
    rising_markup(&book_cards(
        books,
        true,
        "Книги с ростом числа читателей",
        covers,
        observer,
    ))
}

fn rising_markup(cards: &str) -> String {
    format!(
        r#"<section class="section home-rising-section" aria-labelledby="home-rising"><div class="container"><div class="home-section-header-row"><header class="ui-section-header"><h2 id="home-rising" class="ui-section-header__title">Набирают читателей</h2></header></div>{cards}</div></section>"#
    )
}

pub(crate) fn completed_section(
    books: &[PublicBookCard],
    covers: &HashSet<u64>,
    issuer: Option<&dyn ObservationIssuer>,
) -> String {
    if books.is_empty() {
        return String::new();
    }
    format!(
        r#"<section class="section home-completed-section"><div class="container"><div class="home-section-header-row"><header class="ui-section-header"><h2 class="ui-section-header__title">Завершённые произведения</h2></header></div>{}</div></section>"#,
        book_cards(
            books,
            true,
            "Завершённые произведения",
            covers,
            issuer.map(|issuer| (issuer, ExposureSurface::Home)),
        )
    )
}

#[cfg(test)]
mod empty_state_tests {
    use super::*;

    #[test]
    fn empty_home_uses_decorative_silhouettes_not_book_cards() {
        let html = super::super::home_observed(&[], &HashSet::new(), &[], &[], &[], None);
        let html = empty_home_shelves(html.0);
        assert_eq!(html.matches("class=\"home-empty-track\"").count(), 2);
        assert_eq!(html.matches("class=\"home-empty-book\"").count(), 24);
        assert_eq!(
            html.matches("class=\"home-empty-track\" aria-hidden=\"true\"")
                .count(),
            2
        );
        assert!(html.contains("Набирают читателей"));
        assert!(!html.contains(EMPTY_LATEST));
        assert!(!html.contains("href=\"/books/"));
        assert!(!html.contains("data-flow-link"));
        assert!(!html.contains("book-mini-card"));
        assert!(!html.contains("src=\"/covers/"));
    }

    #[test]
    fn real_newest_cards_are_not_replaced() {
        let book = PublicBookCard {
            id: 44,
            title: "Настоящая книга".into(),
            language: "ru".into(),
            author_name: None,
            genres: Vec::new(),
        };
        let html =
            super::super::home_observed(&[book], &HashSet::new(), &[], &[], &[], None).0;
        assert_eq!(empty_home_shelves(html.clone()), html);
    }
}
