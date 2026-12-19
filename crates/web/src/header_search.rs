//! SEARCH-V2.1: bounded, live-session suggestions; full results use /catalog.
use super::{AppState, auth_cookies, cover_http, pages, public_reader_http};
use axum::{
    extract::{Query, State},
    http::HeaderMap,
    http::StatusCode,
    response::Response,
    Json,
};
use serde::{Deserialize, Serialize};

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
    original_title: Option<String>,
    matched_alias: Option<String>,
    access_level: String,
    cover: bool,
    work_rating: Option<String>,
    chapter_count: u64,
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
    let search =
        search.with_session_digest(public_reader_http::reader_session_digest(&state, &headers));
    let found = match search.quick_suggestions(term).await {
        Ok(items) => items,
        Err(tor_search::SearchError::Invalid) => {
            return auth_cookies::private_response(StatusCode::BAD_REQUEST, &[]);
        }
        Err(tor_search::SearchError::Unavailable) => {
            return auth_cookies::private_response(StatusCode::SERVICE_UNAVAILABLE, &[]);
        }
    };
    let cards: Vec<_> = found
        .iter()
        .take(LIMIT)
        .map(|item| pages::PublicBookCard {
            id: item.id,
            title: item.title.clone(),
            language: String::new(),
            author_name: None,
            genres: Vec::new(),
        })
        .collect();
    // One cover metadata batch, never N+1. Missing covers do not suppress hits.
    let covers = tokio::time::timeout(
        std::time::Duration::from_millis(150),
        cover_http::cover_card_ids(state.covers.as_ref(), &cards),
    )
    .await
    .ok()
    .and_then(Result::ok)
    .unwrap_or_default();
    let items = found
        .into_iter()
        .take(LIMIT)
        .map(|book| Suggestion {
            id: book.id.to_string(),
            title: book.title,
            author: book.author_name,
            original_title: book.original_title,
            matched_alias: book.matched_alias,
            access_level: book.access_level,
            cover: covers.contains(&book.id),
            work_rating: book.work_rating,
            chapter_count: book.chapter_count,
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
