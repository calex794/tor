//! Browser and API adapters for C-08 personal bookmarks.
#![forbid(unsafe_code)]

use super::{deny, session_user, AuthState, LibraryQuery};
use crate::{auth_cookies::private_response, pages};
use axum::{
    extract::{Form, Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{Redirect, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use tor_accounts::services::security::session_token_digest;
use tor_reading::services::library::{shelf::ShelfPreference, LibraryError};

#[derive(Deserialize)]
pub(super) struct BookmarkForm {
    csrf_token: Option<String>,
}

#[derive(Serialize)]
struct LibraryItemJson {
    book_id: String,
    title: String,
    pending_deletion: bool,
    ordinary_deleted: bool,
}

#[derive(Serialize)]
struct LibraryJson {
    items: Vec<LibraryItemJson>,
    next_cursor: Option<String>,
}

fn library_status(error: LibraryError) -> StatusCode {
    match error {
        LibraryError::Invalid => StatusCode::BAD_REQUEST,
        LibraryError::NotFound => StatusCode::NOT_FOUND,
        LibraryError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
    }
}

pub(super) async fn api_list(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Query(query): Query<LibraryQuery>,
) -> Response {
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(status) => return deny(status),
    };
    match state
        .bookmarks
        .list_books(actor, query.limit.unwrap_or(30), query.after)
        .await
    {
        Ok(page) => {
            let items = page
                .items
                .into_iter()
                .map(|book| LibraryItemJson {
                    book_id: book.book_id.to_string(),
                    title: book.title,
                    pending_deletion: book.pending_deletion,
                    ordinary_deleted: book.ordinary_deleted,
                })
                .collect();
            private_response(
                Json(LibraryJson {
                    items,
                    next_cursor: page.next_cursor.map(|id| id.to_string()),
                }),
                &[],
            )
        }
        Err(error) => deny(library_status(error)),
    }
}

pub(super) async fn show_add(
    State(state): State<AuthState>,
    Path(id): Path<u64>,
    headers: HeaderMap,
) -> Response {
    match session_user(&state, &headers).await {
        Ok(Some(_)) => (),
        Ok(None) => return private_response(Redirect::to("/login"), &[]),
        Err(status) => return deny(status),
    }
    // The anonymous public_book() gate excludes 18+/21+ even when the
    // signed-in reader is eligible. Recheck the live session and Book tier
    // in the SAME SQL query that returns the Book title for the prompt.
    let digest = state
        .cookies
        .session_token(&headers)
        .map(|token| session_token_digest(&token));
    let book = match state
        .reader
        .public_book_page_for_session(id, 1, None, digest.as_ref())
        .await
    {
        Ok(Some(book)) => book,
        Ok(None) => return deny(StatusCode::NOT_FOUND),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
    private_response(pages::bookmark_prompt(&book, &csrf), &cookies)
}

async fn write(
    state: &AuthState,
    headers: &HeaderMap,
    id: u64,
    form: &BookmarkForm,
    add: bool,
) -> Result<(), StatusCode> {
    if !state.cookies.same_origin(headers)
        || !state
            .cookies
            .valid_csrf(headers, form.csrf_token.as_deref().unwrap_or(""))
    {
        return Err(StatusCode::FORBIDDEN);
    }
    let actor = match session_user(state, headers).await? {
        Some(actor) => actor,
        None => return Err(StatusCode::UNAUTHORIZED),
    };
    let book_id = i64::try_from(id).map_err(|_| StatusCode::BAD_REQUEST)?;
    let result = if add {
        state.bookmarks.add_book(actor, book_id).await
    } else {
        state.bookmarks.remove_book(actor, book_id).await
    };
    result.map_err(library_status)
}

pub(super) async fn api_add(
    State(state): State<AuthState>,
    Path(id): Path<u64>,
    headers: HeaderMap,
    Form(form): Form<BookmarkForm>,
) -> Response {
    match write(&state, &headers, id, &form, true).await {
        Ok(()) => private_response(StatusCode::NO_CONTENT, &[]),
        Err(status) => deny(status),
    }
}

pub(super) async fn api_delete(
    State(state): State<AuthState>,
    Path(id): Path<u64>,
    headers: HeaderMap,
    Form(form): Form<BookmarkForm>,
) -> Response {
    match write(&state, &headers, id, &form, false).await {
        Ok(()) => private_response(StatusCode::NO_CONTENT, &[]),
        Err(status) => deny(status),
    }
}

pub(super) async fn browser_add(
    State(state): State<AuthState>,
    Path(id): Path<u64>,
    headers: HeaderMap,
    Form(form): Form<BookmarkForm>,
) -> Response {
    match write(&state, &headers, id, &form, true).await {
        Ok(()) => private_response(Redirect::to("/me/library"), &[]),
        Err(status) => deny(status),
    }
}

pub(super) async fn browser_remove(
    State(state): State<AuthState>,
    Path(id): Path<u64>,
    headers: HeaderMap,
    Form(form): Form<BookmarkForm>,
) -> Response {
    match write(&state, &headers, id, &form, false).await {
        Ok(()) => private_response(Redirect::to("/me/library"), &[]),
        Err(status) => deny(status),
    }
}

#[derive(Deserialize)]
pub(super) struct ShelfPreferenceForm {
    csrf_token: Option<String>,
    reading_state: Option<String>,
    favorite: Option<String>,
    set_favorite: Option<String>,
}

pub(super) async fn browser_preferences(
    State(state): State<AuthState>,
    Path(id): Path<u64>,
    headers: HeaderMap,
    Form(form): Form<ShelfPreferenceForm>,
) -> Response {
    if !state.cookies.same_origin(&headers)
        || !state
            .cookies
            .valid_csrf(&headers, form.csrf_token.as_deref().unwrap_or(""))
    {
        return deny(StatusCode::FORBIDDEN);
    }
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(status) => return deny(status),
    };
    let Some(token) = state.cookies.session_token(&headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    let Ok(book_id) = i64::try_from(id) else {
        return deny(StatusCode::BAD_REQUEST);
    };
    let digest = session_token_digest(&token);
    let result = if let Some(value) = form.set_favorite.as_deref() {
        if form.reading_state.is_some() || form.favorite.is_some() {
            return deny(StatusCode::BAD_REQUEST);
        }
        let favorite = match value {
            "1" => true,
            "0" => false,
            _ => return deny(StatusCode::BAD_REQUEST),
        };
        state
            .bookmarks
            .set_shelf_favorite(actor, &digest, book_id, favorite)
            .await
    } else {
        let Some(reading_state) = form.reading_state.as_deref() else {
            return deny(StatusCode::UNPROCESSABLE_ENTITY);
        };
        let preference = match ShelfPreference::parse(reading_state, form.favorite.as_deref()) {
            Ok(preference) => preference,
            Err(error) => return deny(library_status(error)),
        };
        state
            .bookmarks
            .set_shelf_preference(actor, &digest, book_id, preference)
            .await
    };
    match result {
        Ok(()) => private_response(Redirect::to("/me/library?view=saved"), &[]),
        Err(error) => deny(library_status(error)),
    }
}
