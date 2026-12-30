//! S009: browser collection management. A collection is never a paid entitlement.
use crate::{
    auth_cookies::{private_response, CookiePolicy},
    pages::{escape_html, layout, layout_with_seo, seo_head},
};
use axum::{
    extract::{DefaultBodyLimit, Form, Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode},
    response::{Redirect, Response},
    routing::{get, post},
    Router,
};
use serde::Deserialize;
use tor_accounts::{
    repositories::PgAccounts,
    services::security::{generate_session_token, session_token_digest},
};
use tor_social::repositories::{
    book_collections::{CollectionError, PgBookCollections},
    collection_feedback::PgCollectionFeedback,
};

mod book_page;
mod detail_page;

#[derive(Clone)]
struct CollectionState {
    accounts: PgAccounts,
    collections: PgBookCollections,
    feedback: PgCollectionFeedback,
    cookies: CookiePolicy,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateForm {
    book_id: Option<i64>,
    title: String,
    visibility: String,
    request_key: String,
    csrf_token: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct EditForm {
    title: String,
    visibility: String,
    expected_revision: i64,
    csrf_token: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct BookForm {
    book_id: i64,
    expected_revision: i64,
    csrf_token: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ActionForm {
    expected_revision: i64,
    csrf_token: String,
}
#[derive(Default, Deserialize)]
struct CollectionSearch {
    q: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RatingForm {
    rating: i16,
    csrf_token: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CommentForm {
    body: String,
    request_key: String,
    csrf_token: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CommentDeleteForm {
    csrf_token: String,
}

pub(super) fn router(accounts: PgAccounts, cookies: CookiePolicy) -> Router {
    let collections = PgBookCollections::new(accounts.pool().clone());
    let feedback = PgCollectionFeedback::new(accounts.pool().clone());
    let state = CollectionState {
        accounts,
        collections,
        feedback,
        cookies,
    };
    Router::new()
        .route("/collections", get(index).post(create))
        .route("/collections/{id}", get(detail))
        .route("/collections/{id}/edit", post(edit))
        .route("/collections/{id}/books", post(add_book))
        .route(
            "/collections/{id}/books/{book_id}/remove",
            post(remove_book),
        )
        .route("/collections/{id}/delete", post(delete))
        .route("/collections/{id}/rate", post(rate))
        .route("/collections/{id}/comments", post(comment))
        .route(
            "/collections/{id}/comments/{comment_id}/delete",
            post(remove_comment),
        )
        .layer(DefaultBodyLimit::max(32 * 1024))
        .with_state(state)
}
async fn viewer(s: &CollectionState, h: &HeaderMap) -> Result<Option<i64>, StatusCode> {
    let Some(raw) = s.cookies.session_token(h) else {
        return Ok(None);
    };
    s.accounts
        .active_session_user(&session_token_digest(&raw))
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)
}
async fn actor(s: &CollectionState, h: &HeaderMap) -> Result<i64, StatusCode> {
    let raw = s.cookies.session_token(h).ok_or(StatusCode::UNAUTHORIZED)?;
    s.accounts
        .active_session_user(&session_token_digest(&raw))
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        .ok_or(StatusCode::UNAUTHORIZED)
}
fn status(error: CollectionError) -> StatusCode {
    match error {
        CollectionError::Invalid => StatusCode::BAD_REQUEST,
        CollectionError::NotFound => StatusCode::NOT_FOUND,
        CollectionError::Conflict => StatusCode::CONFLICT,
        CollectionError::RateLimited => StatusCode::TOO_MANY_REQUESTS,
        CollectionError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
    }
}
fn failed(error: CollectionError) -> Response {
    private_response(status(error), &[])
}
fn denied(code: StatusCode) -> Response {
    private_response(code, &[])
}
fn page(title: &str, body: &str, cookies: &[String]) -> Response {
    collection_response(layout(title, "Подборки книг", body), cookies)
}
fn collection_response(html: axum::response::Html<String>, cookies: &[String]) -> Response {
    let mut response = private_response(html, cookies);
    response.headers_mut().insert(
        "x-robots-tag",
        HeaderValue::from_static("noindex, nofollow, noarchive"),
    );
    response
}
fn form_allowed(s: &CollectionState, h: &HeaderMap, csrf: &str) -> bool {
    s.cookies.same_origin(h) && s.cookies.valid_csrf(h, csrf)
}
async fn index(
    State(s): State<CollectionState>,
    Query(query): Query<book_page::IndexQuery>,
    h: HeaderMap,
) -> Response {
    let viewer = match viewer(&s, &h).await {
        Ok(v) => v,
        Err(code) => return denied(code),
    };
    if let Some(book) = query.book_id {
        return book_page::filtered(&s, &h, viewer, book, query).await;
    }
    book_page::general(&s, &h, viewer, query).await
}
async fn detail(
    State(s): State<CollectionState>,
    Path(id): Path<i64>,
    Query(query): Query<CollectionSearch>,
    h: HeaderMap,
) -> Response {
    let viewer = match viewer(&s, &h).await {
        Ok(v) => v,
        Err(code) => return denied(code),
    };
    let detail = match s.collections.detail(viewer, id).await {
        Ok(v) => v,
        Err(e) => return failed(e),
    };
    let q = query.q.as_deref().unwrap_or("").trim();
    let candidates = if detail.viewer_is_owner && !q.is_empty() {
        match s
            .collections
            .find_addable_books(detail.collection.owner_user_id, id, q)
            .await
        {
            Ok(books) => books,
            Err(e) => return failed(e),
        }
    } else {
        Vec::new()
    };
    let feedback = if detail.collection.visibility == "public" {
        match s.feedback.read_public(id, viewer).await {
            Ok(state) => Some(state),
            Err(e) => return failed(e),
        }
    } else {
        None
    };
    let book_ids: Vec<i64> = detail.books.iter().map(|book| book.id).collect();
    let appearance = match s.collections.presentation(id, viewer, &book_ids).await {
        Ok(value) => value,
        Err(error) => return failed(error),
    };
    let (csrf, cookies) = s.cookies.csrf_for_page(&h);
    let body = detail_page::detail_html(
        &detail,
        &appearance,
        &csrf,
        q,
        &candidates,
        viewer,
        feedback.as_ref(),
    );
    // Never use an owner's private collection metadata or candidate list in the head.
    if detail.collection.visibility == "public" {
        // The existing cover projection additionally requires BASIC access.
        let cover = detail
            .books
            .iter()
            .find(|book| appearance.cover_book_ids.contains(&book.id))
            .and_then(|book| u64::try_from(book.id).ok());
        if let Ok(id) = u64::try_from(detail.collection.id) {
            let description = if detail.collection.description.trim().is_empty() {
                "Публичная подборка книг на Пандаолейт."
            } else {
                &detail.collection.description
            };
            let head = seo_head::collection_head(id, &detail.collection.title, description, cover);
            return collection_response(
                layout_with_seo("Подборка книг", description, &body, &head),
                &cookies,
            );
        }
    }
    page("Подборка книг", &body, &cookies)
}
async fn create(
    State(s): State<CollectionState>,
    h: HeaderMap,
    Form(f): Form<CreateForm>,
) -> Response {
    if !form_allowed(&s, &h, &f.csrf_token) {
        return denied(StatusCode::FORBIDDEN);
    }
    let actor = match actor(&s, &h).await {
        Ok(actor) => actor,
        Err(e) => return denied(e),
    };
    let result = if let Some(book) = f.book_id {
        s.collections
            .create_for_book(actor, &f.title, &f.visibility, &f.request_key, book)
            .await
    } else {
        s.collections
            .create(actor, &f.title, &f.visibility, &f.request_key)
            .await
    };
    match result {
        Ok(c) => private_response(Redirect::to(&format!("/collections/{}", c.id)), &[]),
        Err(e) => failed(e),
    }
}
async fn edit(
    State(s): State<CollectionState>,
    Path(id): Path<i64>,
    h: HeaderMap,
    Form(f): Form<EditForm>,
) -> Response {
    if !form_allowed(&s, &h, &f.csrf_token) {
        return denied(StatusCode::FORBIDDEN);
    }
    let actor = match actor(&s, &h).await {
        Ok(actor) => actor,
        Err(e) => return denied(e),
    };
    match s
        .collections
        .update_metadata_if_current(actor, id, f.expected_revision, &f.title, &f.visibility)
        .await
    {
        Ok(_) => private_response(Redirect::to(&format!("/collections/{id}")), &[]),
        Err(e) => failed(e),
    }
}
async fn add_book(
    State(s): State<CollectionState>,
    Path(id): Path<i64>,
    h: HeaderMap,
    Form(f): Form<BookForm>,
) -> Response {
    if !form_allowed(&s, &h, &f.csrf_token) {
        return denied(StatusCode::FORBIDDEN);
    }
    let actor = match actor(&s, &h).await {
        Ok(actor) => actor,
        Err(e) => return denied(e),
    };
    match s
        .collections
        .add_book(actor, id, f.expected_revision, f.book_id)
        .await
    {
        Ok(_) => private_response(Redirect::to(&format!("/collections/{id}")), &[]),
        Err(e) => failed(e),
    }
}
async fn remove_book(
    State(s): State<CollectionState>,
    Path((id, book_id)): Path<(i64, i64)>,
    h: HeaderMap,
    Form(f): Form<ActionForm>,
) -> Response {
    if !form_allowed(&s, &h, &f.csrf_token) {
        return denied(StatusCode::FORBIDDEN);
    }
    let actor = match actor(&s, &h).await {
        Ok(actor) => actor,
        Err(e) => return denied(e),
    };
    match s
        .collections
        .remove_book_if_current(actor, id, f.expected_revision, book_id)
        .await
    {
        Ok(_) => private_response(Redirect::to(&format!("/collections/{id}")), &[]),
        Err(e) => failed(e),
    }
}
async fn delete(
    State(s): State<CollectionState>,
    Path(id): Path<i64>,
    h: HeaderMap,
    Form(f): Form<ActionForm>,
) -> Response {
    if !form_allowed(&s, &h, &f.csrf_token) {
        return denied(StatusCode::FORBIDDEN);
    }
    let actor = match actor(&s, &h).await {
        Ok(actor) => actor,
        Err(e) => return denied(e),
    };
    match s
        .collections
        .delete_owned_collection(actor, id, f.expected_revision)
        .await
    {
        Ok(_) => private_response(Redirect::to("/collections"), &[]),
        Err(e) => failed(e),
    }
}

async fn rate(
    State(s): State<CollectionState>,
    Path(id): Path<i64>,
    h: HeaderMap,
    Form(f): Form<RatingForm>,
) -> Response {
    if !form_allowed(&s, &h, &f.csrf_token) {
        return denied(StatusCode::FORBIDDEN);
    }
    let actor = match actor(&s, &h).await {
        Ok(actor) => actor,
        Err(e) => return denied(e),
    };
    match s.feedback.save_rating(actor, id, f.rating).await {
        Ok(()) => private_response(
            Redirect::to(&format!("/collections/{id}#collection-feedback")),
            &[],
        ),
        Err(e) => failed(e),
    }
}

async fn comment(
    State(s): State<CollectionState>,
    Path(id): Path<i64>,
    h: HeaderMap,
    Form(f): Form<CommentForm>,
) -> Response {
    if !form_allowed(&s, &h, &f.csrf_token) {
        return denied(StatusCode::FORBIDDEN);
    }
    let actor = match actor(&s, &h).await {
        Ok(actor) => actor,
        Err(e) => return denied(e),
    };
    match s
        .feedback
        .add_comment(actor, id, &f.body, &f.request_key)
        .await
    {
        Ok(_) => private_response(
            Redirect::to(&format!("/collections/{id}#collection-feedback")),
            &[],
        ),
        Err(e) => failed(e),
    }
}

async fn remove_comment(
    State(s): State<CollectionState>,
    Path((id, comment_id)): Path<(i64, i64)>,
    h: HeaderMap,
    Form(f): Form<CommentDeleteForm>,
) -> Response {
    if !form_allowed(&s, &h, &f.csrf_token) {
        return denied(StatusCode::FORBIDDEN);
    }
    let actor = match actor(&s, &h).await {
        Ok(actor) => actor,
        Err(e) => return denied(e),
    };
    match s.feedback.delete_comment(actor, id, comment_id).await {
        Ok(()) => private_response(
            Redirect::to(&format!("/collections/{id}#collection-feedback")),
            &[],
        ),
        Err(e) => failed(e),
    }
}
