use super::{escape_html, PublicBookCard};
use crate::pages::book_card_parts::mini_cover;
use std::{collections::{HashMap, HashSet}, fmt::Write};
use tor_search::domain::catalog_filters::CatalogCardDetails;
use tor_search::domain::seo_urls::BookUrl;

/// NEwBOO BookCard layout, with real PostgreSQL-backed author and genre metadata.
pub(super) fn book_cards(
    books: &[PublicBookCard],
    shelf: bool,
    shelf_label: &str,
    covers: &HashSet<u64>,
    observer: super::Observer<'_>,
) -> String {
    render_cards(books, shelf, shelf_label, covers, observer, false, None)
}

pub(super) fn catalog_cards(
    books: &[PublicBookCard],
    covers: &HashSet<u64>,
    observer: super::Observer<'_>,
    metadata: Option<&HashMap<u64, CatalogCardDetails>>,
) -> String {
    render_cards(books, false, "", covers, observer, true, metadata)
}

fn render_cards(
    books: &[PublicBookCard],
    shelf: bool,
    shelf_label: &str,
    covers: &HashSet<u64>,
    observer: super::Observer<'_>,
    catalog: bool,
    metadata: Option<&HashMap<u64, CatalogCardDetails>>,
) -> String {
    if books.is_empty() {
        return "<div class=\"ui-empty-state\"><h3 class=\"ui-empty-state__title\">Каталог пока наполняется</h3><p class=\"ui-empty-state__text\">В каталоге пока нет опубликованных книг.</p></div>".to_owned();
    }
    let mut html = if shelf {
        format!(
            "<div class=\"home-shelf__track\" aria-label=\"{}\">",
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
        let (age, extra) = metadata
            .and_then(|rows| rows.get(&book.id))
            .map(super::complete::card_details)
            .unwrap_or_default();
        details.push_str(&extra);
        let variant = if shelf {
            "book-mini-card--shelf"
        } else {
            "book-mini-card--compact"
        };
        let cover = mini_cover(book.id, covers.contains(&book.id));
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
            "<article class=\"book-mini-card {variant}\"{observation}><a data-flow-link class=\"book-mini-card__link\" href=\"{href}\" aria-label=\"{title}\">{cover}{age}<div class=\"book-mini-card__body\"><h3 class=\"book-mini-card__title\" title=\"{title}\">{title}</h3>{details}</div></a></article>",
        )
        .expect("format String");
    }
    html.push_str("</div>");
    html
}
