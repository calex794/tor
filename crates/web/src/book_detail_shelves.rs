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
) -> Html<String> {
    let mut random = String::new();
    for book in shelves.creator_random.iter().take(12) {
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
    for book in shelves.team.iter().take(6) {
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
    for book in shelves.creator_top.iter().take(30) {
        creator.push_str(&card(book, covers, issuer, true));
    }
    let creator = if creator.is_empty() {
        String::new()
    } else {
        format!(
            r#"<section class="book-detail-cover-panel book-detail-creator-top"><h2>Другие книги переводчика</h2><div class="book-detail-creator-list" tabindex="0" role="region" aria-label="Книги переводчика по лайкам">{creator}</div></section>"#
        )
    };
    Html(
        html.0
            .replace("<!--BOOK_CREATOR_RANDOM-->", &random)
            .replace("<!--BOOK_TEAM_SHELF-->", &team)
            .replace("<!--BOOK_CREATOR_TOP-->", &creator),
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
    html: Html<String>,
    issuer: Option<&dyn ObservationIssuer>,
) -> Html<String> {
    let result = tokio::time::timeout(Duration::from_millis(150), async {
        let related = async {
            if !crate::product_defaults::enabled("TOR_RECOMMENDATIONS_ENABLED") {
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
        let (shelves, (day, week)) = tokio::join!(
            related,
            crate::homepage_updates::optional_shelves::book_rank_cards(state, digest)
        );
        let shelves = shelves.unwrap_or_default();
        let ids: HashSet<_> = shelves
            .creator_random
            .iter()
            .chain(&shelves.creator_top)
            .chain(&shelves.team)
            .filter_map(|card| u64::try_from(card.id).ok())
            .chain(day.iter().chain(&week).map(|book| book.id))
            .collect();
        let ids: Vec<_> = ids.into_iter().collect();
        let covers = match state.covers.as_ref() {
            Some(delivery) if !ids.is_empty() => delivery
                .available_card_ids(&ids)
                .await
                .unwrap_or_default(),
            _ => HashSet::new(),
        };
        (shelves, day, week, covers)
    })
    .await
    .unwrap_or_default();
    let (shelves, day, week, covers) = result;
    let html = render(html, &shelves, &covers, issuer);
    Html(
        html.0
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
        let html = render(Html(markers.into()), &shelves, &HashSet::from([1]), None).0;
        assert_eq!(html.matches("class=\"book-detail-cover-card\"").count(), 48);
        assert!(html.contains("&amp;Название 1"));
        assert!(html.contains("/covers/1/card.webp"));
        assert!(!html.contains("/covers/2/card.webp"));
        assert!(!html.contains("href=\"/books/31\""));
        assert!(html.contains("aria-label=\"Книги команды\""));
        assert!(
            render(
                Html(markers.into()),
                &BookPageShelves::default(),
                &HashSet::new(),
                None,
            )
            .0
            .is_empty()
        );
    }
}
