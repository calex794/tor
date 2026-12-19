//! Separately authorized read-only page over F's current public-book report.
use super::{administrator, secure, AudienceState};
use axum::{
    extract::{rejection::QueryRejection, Query, State},
    http::{HeaderMap, StatusCode},
    response::Response,
};
use serde::Deserialize;
use std::time::Duration;
use tokio::time::{timeout_at, Instant};
use tor_recommendations::services::audience::{books::BookDiscoveryQuery, DiscoveryError};

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct BooksQuery {
    days: Option<i32>,
    genre: Option<String>,
    tag: Option<String>,
    without_genre: Option<bool>,
    without_tag: Option<bool>,
    after_id: Option<i64>,
    view: Option<String>,
    book_id: Option<i64>,
    before_slots: Option<i64>,
}

impl BooksQuery {
    fn validated(self) -> Result<BookDiscoveryQuery, DiscoveryError> {
        BookDiscoveryQuery::with_missing(
            self.days.unwrap_or(7),
            self.genre,
            self.tag,
            self.without_genre.unwrap_or(false),
            self.without_tag.unwrap_or(false),
            self.after_id,
        )
    }
}

pub(super) async fn page(
    State(state): State<AudienceState>,
    headers: HeaderMap,
    query: Result<Query<BooksQuery>, QueryRejection>,
) -> Response {
    let deadline = Instant::now() + Duration::from_millis(950);
    match timeout_at(deadline, administrator(&state, &headers)).await {
        Ok(Ok(())) => {}
        Ok(Err(status)) => return secure(status),
        Err(_) => return secure(StatusCode::SERVICE_UNAVAILABLE),
    }
    let Some(_report) = crate::flow_navigation::admit() else {
        return secure(StatusCode::SERVICE_UNAVAILABLE);
    };
    let Ok(Query(query)) = query else {
        return secure(StatusCode::BAD_REQUEST);
    };
    if let Some(view) = query.view.as_deref() {
        if query.genre.is_some()
            || query.tag.is_some()
            || query.without_genre.is_some()
            || query.without_tag.is_some()
        {
            return secure(StatusCode::BAD_REQUEST);
        }
        if view == "quality" && query.book_id.is_none() && query.before_slots.is_none() {
            return super::quality::page(
                &state,
                &headers,
                query.days.unwrap_or(7),
                query.after_id.unwrap_or(0),
                deadline,
            )
            .await;
        }
        let Some(view) =
            super::duration::select(view, query.book_id, query.after_id, query.before_slots)
        else {
            return secure(StatusCode::BAD_REQUEST);
        };
        return super::duration::page(&state, query.days.unwrap_or(7), view, deadline).await;
    }
    if query.book_id.is_some() || query.before_slots.is_some() {
        return secure(StatusCode::BAD_REQUEST);
    }
    let Ok(query) = query.validated() else {
        return secure(StatusCode::BAD_REQUEST);
    };
    let report = match timeout_at(deadline, state.discovery.books_report(&query)).await {
        Ok(Ok(report)) => Some(report),
        Ok(Err(DiscoveryError::Invalid)) => return secure(StatusCode::BAD_REQUEST),
        _ => None,
    };
    secure((
        if report.is_some() {
            StatusCode::OK
        } else {
            StatusCode::SERVICE_UNAVAILABLE
        },
        super::render::books::page(&query, report.as_ref()),
    ))
}
