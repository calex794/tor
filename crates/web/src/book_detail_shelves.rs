//! Optional relation shelves use REC's live ACL and the real cover authority.
use super::{pages, AppState};
use axum::{http::HeaderMap, response::Html};
use std::{collections::HashSet, time::Duration};
use tor_contracts::exposure::{CardObservation, ExposureSurface, ObservationIssuer};
use tor_recommendations::repositories::{
    feedback::{BookPageShelves, BookShelfCard},
    PgRecommendations,
};

fn card(
    book: &BookShelfCard,
    covers: &HashSet<u64>,
    issuer: Option<&dyn ObservationIssuer>,
    with_title: bool,
) -> String {
    let title = pages::escape_html(&book.title);
    let id = book.id;
    let cover = pages::book_card_parts::mini_cover(
        id,
        u64::try_from(id).is_ok_and(|id| covers.contains(&id)),
    );
    let proof = crate::flow_exposure::attributes(
        issuer,
        CardObservation {
            book_id: id,
            surface: ExposureSurface::BookDetail,
            editorial: None,
        },
    );
    let label = if with_title {
        format!("<span>{title}</span>")
    } else {
        String::new()
    };
    format!(
        r#"<article class="book-detail-cover-card"{proof}><a class="book-detail-cover-link" data-flow-link href="/books/{id}" title="{title}" aria-label="{title}">{cover}{label}</a></article>"#
    )
}

fn render(
    html: Html<String>,
    shelves: &BookPageShelves,
    covers: &HashSet<u64>,
    issuer: Option<&dyn ObservationIssuer>,
    excluded: &[i64],
) -> Html<String> {
    // Reserve manually shown IDs first, then team cards, then owner cards.
    // No additional query or cross-page state. Shorter shelves are acceptable.
    let mut seen: HashSet<i64> = excluded.iter().copied().collect();
    let team_cards: Vec<_> = shelves
        .team
        .iter()
        .filter(|book| book.id > 0 && seen.insert(book.id))
        .take(6)
        .collect();
    let creator_cards: Vec<_> = shelves
        .creator_top
        .iter()
        .filter(|book| book.id > 0 && seen.insert(book.id))
        .take(30)
        .collect();
    let mut random = String::new();
    for book in shelves
        .creator_random
        .iter()
        .filter(|book| book.id > 0 && seen.insert(book.id))
        .take(12)
    {
        random.push_str(&card(book, covers, issuer, false));
    }
    let random = if random.is_empty() {
        String::new()
    } else {
        format!(
            r#"<div class="book-detail-random-shelf" role="region" tabindex="0" aria-label="Случайные книги переводчика">{random}</div>"#
        )
    };
    let mut team = String::new();
    for book in team_cards {
        team.push_str(&card(book, covers, issuer, false));
    }
    let team = if team.is_empty() {
        String::new()
    } else {
        format!(
            r#"<section class="book-detail-cover-panel" aria-label="Книги команды"><div class="book-detail-cover-grid">{team}</div></section>"#
        )
    };
    let mut creator = String::new();
    for book in creator_cards {
        creator.push_str(&card(book, covers, issuer, true));
    }
    let creator = if creator.is_empty() {
        String::new()
    } else {
        format!(
            r#"<section class="book-detail-cover-panel book-detail-creator-top"><h2>Другие книги переводчика</h2><div class="book-detail-creator-list" tabindex="0" role="region" aria-label="Другие книги переводчика">{creator}</div></section>"#
        )
    };
    Html(
        html.0
            .replace("<!--BOOK_CREATOR_RANDOM-->", &random)
            .replace("<!--BOOK_TEAM_SHELF-->", &team)
            .replace("<!--BOOK_CREATOR_TOP-->", &creator),
    )
}

fn co_read_panel(
    books: &[pages::PublicBookCard],
    covers: &HashSet<u64>,
    issuer: Option<&dyn ObservationIssuer>,
) -> String {
    let cards: String = books
        .iter()
        .take(6)
        .filter_map(|book| {
            let id = i64::try_from(book.id).ok()?;
            Some(card(
                &BookShelfCard {
                    id,
                    title: book.title.clone(),
                },
                covers,
                issuer,
                false,
            ))
        })
        .collect();
    if cards.is_empty() {
        return String::new();
    }
    format!(
        r#"<section class="book-detail-cover-panel" aria-label="Также читают"><div class="book-detail-cover-grid">{cards}</div></section>"#
    )
}

fn rank_card(
    book: Option<&pages::PublicBookCard>,
    weekly: bool,
    covers: &HashSet<u64>,
    issuer: Option<&dyn ObservationIssuer>,
) -> String {
    let Some(book) = book else {
        return String::new();
    };
    let Ok(id) = i64::try_from(book.id) else {
        return String::new();
    };
    let (label, period) = if weekly {
        ("Топ недели", "week")
    } else {
        ("Топ дня", "day")
    };
    let shelf = BookShelfCard {
        id,
        title: book.title.clone(),
    };
    let card = card(&shelf, covers, issuer, true);
    format!(
        r#"<section class="book-detail-top book-detail-top--{period}" aria-label="{label}"><h2>{label}</h2>{card}</section>"#
    )
}

pub(super) async fn attach(
    state: &AppState,
    headers: &HeaderMap,
    book: i64,
    has_creator: bool,
    html: Html<String>,
    related_ids: &[i64],
    issuer: Option<&dyn ObservationIssuer>,
) -> Html<String> {
    let result = tokio::time::timeout(Duration::from_millis(150), async {
        let related = async {
            // The canonical book projection already checks active owner membership.
            // No owner means no creator or team shelf; other shelves remain independent.
            if !has_creator || !crate::product_defaults::enabled("TOR_RECOMMENDATIONS_ENABLED") {
                return None;
            }
            let catalog = state.postgres.as_ref()?;
            let control = state.follow_control.as_ref()?;
            let actor = control.verified_reader(headers).await.ok()?;
            PgRecommendations::new(catalog.pool())
                .book_page_shelves(actor, book)
                .await
                .ok()
        };
        let digest = crate::public_reader_http::reader_session_digest(state, headers);
        let (shelves, ranks, together) = tokio::join!(
            tokio::time::timeout(Duration::from_millis(100), related),
            tokio::time::timeout(
                Duration::from_millis(100),
                crate::homepage_updates::optional_shelves::book_rank_cards(state, digest),
            ),
            tokio::time::timeout(
                Duration::from_millis(100),
                crate::homepage_updates::optional_shelves::co_read_cards(
                    state,
                    digest,
                    u64::try_from(book).unwrap_or_default(),
                ),
            ),
        );
        let (day, week) = ranks.unwrap_or_default();
        let together = together.unwrap_or_default();
        let shelves = shelves.ok().flatten();
        let shelves = shelves.unwrap_or_default();
        let ids: HashSet<_> = shelves
            .creator_random
            .iter()
            .chain(&shelves.creator_top)
            .chain(&shelves.team)
            .filter_map(|card| u64::try_from(card.id).ok())
            .chain(day.iter().chain(&week).map(|book| book.id))
            .chain(together.iter().map(|book| book.id))
            .collect();
        let ids: Vec<_> = ids.into_iter().collect();
        let covers = match state.covers.as_ref() {
            Some(delivery) if !ids.is_empty() => {
                delivery.available_card_ids(&ids).await.unwrap_or_default()
            }
            _ => HashSet::new(),
        };
        (shelves, day, week, together, covers)
    })
    .await
    .unwrap_or_default();
    let (shelves, day, week, together, covers) = result;
    let mut excluded = related_ids.to_vec();
    excluded.push(book);
    let html = render(html, &shelves, &covers, issuer, &excluded);
    let mut seen: HashSet<_> = excluded.into_iter().collect();
    for card in shelves.team.iter().chain(&shelves.creator_top) {
        seen.insert(card.id);
    }
    let mut distinct = |id| i64::try_from(id).is_ok_and(|value| seen.insert(value));
    let together: Vec<_> = together
        .into_iter()
        .filter(|row| distinct(row.id))
        .collect();
    let day = day.filter(|row| distinct(row.id));
    let week = week.filter(|row| distinct(row.id));
    let co_read = co_read_panel(&together, &covers, issuer);
    Html(
        html.0
            .replace("<!--BOOK_CO_READ-->", &co_read)
            .replace(
                "<!--BOOK_TOP_DAY-->",
                &rank_card(day.as_ref(), false, &covers, issuer),
            )
            .replace(
                "<!--BOOK_TOP_WEEK-->",
                &rank_card(week.as_ref(), true, &covers, issuer),
            ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn co_read_panel_never_invents_or_exceeds_six_cards() {
        let books: Vec<_> = (1..=8)
            .map(|id| pages::PublicBookCard {
                id,
                title: format!("Book {id}"),
                language: "ru".into(),
                author_name: None,
                genres: Vec::new(),
            })
            .collect();
        let html = co_read_panel(&books, &HashSet::new(), None);
        assert!(html.contains("Также читают"));
        assert_eq!(html.matches("class=\"book-detail-cover-card\"").count(), 6);
        assert!(!html.contains("/books/7"));
        assert!(co_read_panel(&[], &HashSet::new(), None).is_empty());
    }

    #[test]
    fn each_rank_has_one_card_and_no_fabricated_empty_state() {
        let book = pages::PublicBookCard {
            id: 8,
            title: "Тест & книга".into(),
            language: "ru".into(),
            author_name: None,
            genres: Vec::new(),
        };
        for weekly in [false, true] {
            let html = rank_card(Some(&book), weekly, &HashSet::from([8]), None);
            assert_eq!(html.matches("class=\"book-detail-cover-card\"").count(), 1);
            assert_eq!(html.matches("/covers/8/card.webp").count(), 1);
            assert!(html.contains("Тест &amp; книга"));
        }
        assert!(rank_card(None, false, &HashSet::new(), None).is_empty());
    }

    #[test]
    fn shelves_use_only_supplied_books_and_real_cover_availability() {
        let books: Vec<_> = (1..=35)
            .map(|id| BookShelfCard {
                id,
                title: format!("&Название {id}"),
            })
            .collect();
        let shelves = BookPageShelves {
            creator_random: books.clone(),
            creator_top: books.clone(),
            team: books,
        };
        let markers = "<!--BOOK_CREATOR_RANDOM--><!--BOOK_TEAM_SHELF--><!--BOOK_CREATOR_TOP-->";
        let html = render(
            Html(markers.into()),
            &shelves,
            &HashSet::from([3]),
            None,
            &[1, 2],
        )
        .0;
        assert_eq!(html.matches("class=\"book-detail-cover-card\"").count(), 33);
        assert!(html.contains("&amp;Название 3"));
        assert!(html.contains("/covers/3/card.webp"));
        assert!(!html.contains("/covers/2/card.webp"));
        assert!(!html.contains("href=\"/books/1\""));
        for id in 3..=35 {
            assert_eq!(html.matches(&format!("href=\"/books/{id}\"")).count(), 1);
        }
        assert!(html.contains("aria-label=\"Книги команды\""));
        assert!(render(
            Html(markers.into()),
            &BookPageShelves::default(),
            &HashSet::new(),
            None,
            &[],
        )
        .0
        .is_empty());
    }
}
