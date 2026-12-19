//! SEARCH-V2.1: bounded, live-session suggestions; full results use /catalog.
use super::{AppState, auth_cookies, cover_http, pages, public_reader_http};
use axum::{
    Json,
    extract::{Query, State},
    http::HeaderMap,
    http::StatusCode,
    response::Response,
};
use serde::{Deserialize, Serialize};
use tor_search::repositories::CatalogFacets;

const LIMIT: usize = 8;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SuggestionQuery {
    q: String,
}

#[derive(Serialize)]
struct Suggestion {
    id: String,
    title: String,
    author: String,
    cover: bool,
}

fn validated_term(raw: &str) -> Result<Option<&str>, StatusCode> {
    let term = raw.trim();
    if raw.chars().any(char::is_control) || term.chars().count() > 80 {
        return Err(StatusCode::BAD_REQUEST);
    }
    Ok((term.chars().count() >= 2).then_some(term))
}

pub(super) async fn suggestions(
    State(state): State<AppState>,
    Query(query): Query<SuggestionQuery>,
    headers: HeaderMap,
) -> Response {
    let term = match validated_term(&query.q) {
        Ok(Some(term)) => term,
        Ok(None) => return auth_cookies::private_response(Json(Vec::<Suggestion>::new()), &[]),
        Err(status) => return auth_cookies::private_response(status, &[]),
    };
    let Some(search) = state.search.as_ref() else {
        return auth_cookies::private_response(StatusCode::SERVICE_UNAVAILABLE, &[]);
    };
    // Never accept age, viewer, cursor, or an arbitrary limit from the browser.
    // The existing search repository rechecks the live session on its SQL read.
    let search = search.with_session_digest(public_reader_http::reader_session_digest(
        &state, &headers,
    ));
    let result = search
        .search_catalog(
            CatalogFacets {
                term,
                language: None,
                genre: None,
                tag: None,
                fandom: None,
            },
            None,
            LIMIT,
            None,
        )
        .await;
    let page = match result {
        Ok(page) => page,
        Err(tor_search::SearchError::Invalid) => {
            return auth_cookies::private_response(StatusCode::BAD_REQUEST, &[]);
        }
        Err(tor_search::SearchError::Unavailable) => {
            return auth_cookies::private_response(StatusCode::SERVICE_UNAVAILABLE, &[]);
        }
    };
    let cards: Vec<_> = page
        .items
        .into_iter()
        .take(LIMIT)
        .map(|item| pages::PublicBookCard {
            id: item.id,
            title: item.title,
            language: item.language,
            author_name: (!item.author_name.is_empty()).then_some(item.author_name),
            genres: item.genres,
        })
        .collect();
    // One bounded cover metadata batch, never N+1. Cover errors must not
    // prevent the user from seeing otherwise valid results.
    let covers = cover_http::cover_card_ids(state.covers.as_ref(), &cards)
        .await
        .unwrap_or_default();
    let items = cards
        .into_iter()
        .map(|card| Suggestion {
            id: card.id.to_string(),
            title: card.title,
            author: card.author_name.unwrap_or_default(),
            cover: covers.contains(&card.id),
        })
        .collect::<Vec<_>>();
    auth_cookies::private_response(Json(items), &[])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggestion_input_has_a_strict_minimum_and_maximum() {
        assert_eq!(LIMIT, 8);
        assert_eq!(validated_term(" "), Ok(None));
        assert_eq!(validated_term("я"), Ok(None));
        assert_eq!(validated_term(" яб "), Ok(Some("яб")));
        assert_eq!(validated_term("书名"), Ok(Some("书名")));
        assert_eq!(validated_term("a\nb"), Err(StatusCode::BAD_REQUEST));
        assert_eq!(
            validated_term(&"я".repeat(81)),
            Err(StatusCode::BAD_REQUEST)
        );
    }
}
