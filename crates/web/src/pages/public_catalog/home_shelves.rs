//! Home-only chapter updates and optional book shelves.
use super::{book_cards, cards::padded_home_cards, escape_html, Observer, PublicBookCard};
use crate::pages::book_card_parts;
use std::{collections::HashSet, fmt::Write};
use tor_contracts::exposure::{ExposureSurface, ObservationIssuer};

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
    rising_markup(&padded_home_cards(
        books,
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

