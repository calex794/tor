//! S009: browser collection management. A collection is never a paid entitlement.
use crate::{
    auth_cookies::{private_response, CookiePolicy},
    pages::{escape_html, layout},
};
use axum::{
    extract::{DefaultBodyLimit, Form, Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode},
    response::{Redirect, Response},
    routing::{get, post},
    Router,
};
use serde::Deserialize;
use std::fmt::Write;
use tor_accounts::{
    repositories::PgAccounts,
    services::security::{generate_session_token, session_token_digest},
};
use tor_social::repositories::{
    book_collections::{
        CollectionBook, CollectionDetail, CollectionError, CollectionPresentation, PgBookCollections,
    },
    collection_feedback::{CollectionFeedback, PgCollectionFeedback},
};

mod book_page;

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
    let mut response = private_response(layout(title, "Подборки книг", body), cookies);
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
    book_page::general(&s, &h, viewer).await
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
    page(
        "Подборка книг",
        &detail_html(
            &detail,
            &appearance,
            &csrf,
            q,
            &candidates,
            viewer,
            feedback.as_ref(),
        ),
        &cookies,
    )
}
fn detail_html(
    data: &CollectionDetail,
    appearance: &CollectionPresentation,
    csrf: &str,
    q: &str,
    candidates: &[CollectionBook],
    viewer: Option<i64>,
    feedback: Option<&CollectionFeedback>,
) -> String {
    let c = &data.collection;
    let title = escape_html(&c.title);
    let description = escape_html(&c.description);
    let visibility = if c.visibility == "private" {
        "Личная коллекция"
    } else {
        "Публичная коллекция"
    };
    let mut fan = String::new();
    for book in data.books.iter().take(5) {
        let cover = crate::pages::book_card_parts::mini_cover(
            book.id,
            appearance.cover_book_ids.contains(&book.id),
        );
        write!(fan, r#"<span class="tor-public-fan__item">{cover}</span>"#).expect("HTML");
    }
    let owner = match appearance.owner_name.as_deref() {
        Some(name) => format!(r#"<span class="tor-public-meta">{}</span>"#, escape_html(name)),
        None => String::new(),
    };
    let rating = match feedback.and_then(|value| value.average_rating) {
        Some(average) => format!(
            r##"<a class="tor-public-rating" href="#collection-feedback" aria-label="Оценка {average:.1} из 5">★ {average:.1}</a>"##
        ),
        None => String::new(),
    };
    let mut html = format!(
        r#"<section class="section tor-public-surface tor-collection"><div class="container">
        <nav class="tor-public-breadcrumbs" aria-label="Навигация"><a href="/collections">Все подборки</a></nav>
        <header class="tor-public-hero"><div class="tor-public-fan" aria-hidden="true">{fan}</div>
        <div class="tor-public-heading"><p class="tor-public-kicker">{visibility}</p>
        <h1>{title}</h1><p class="tor-public-description">{description}</p>
        <div class="tor-public-meta-row">{owner}{rating}<span>Книг: {count}</span></div></div></header>
        <section class="tor-public-panel" aria-labelledby="collection-books"><h2 id="collection-books">Книги коллекции</h2>
        <div class="tor-public-books">"#,
        count = data.books.len(),
    );
    if data.books.is_empty() {
        html.push_str(r#"<p class="ui-empty-state">В коллекции пока нет доступных книг.</p>"#);
    }
    for book in &data.books {
        let book_title = escape_html(&book.title);
        let cover = crate::pages::book_card_parts::mini_cover(
            book.id,
            appearance.cover_book_ids.contains(&book.id),
        );
        write!(
            html,
            r#"<article class="tor-public-book"><a class="tor-public-book__link" href="/books/{id}">{cover}<span class="tor-public-book__title" title="{book_title}">{book_title}</span></a>"#,
            id = book.id,
        )
        .expect("HTML");
        if data.viewer_is_owner {
            write!(
                html,
                r#"<form method="post" action="/collections/{collection}/books/{book}/remove"><input type="hidden" name="expected_revision" value="{revision}"><input type="hidden" name="csrf_token" value="{token}"><button type="submit" class="ui-button ui-button--ghost" aria-label="Убрать {book_title}">Убрать</button></form>"#,
                collection = c.id,
                book = book.id,
                revision = c.revision,
                token = escape_html(csrf),
            )
            .expect("HTML");
        }
        html.push_str("</article>");
    }
    html.push_str("</div></section>");
    if data.viewer_is_owner {
        html.push_str(r#"<details class="tor-public-panel tor-collection-manage" open><summary>Управление коллекцией</summary>"#);
        let private_selected = if c.visibility == "private" {
            "selected"
        } else {
            ""
        };
        let public_selected = if c.visibility == "public" {
            "selected"
        } else {
            ""
        };
        write!(
            html,
            r#"<h2>Изменить подборку</h2>
            <form method="post" action="/collections/{}/edit">
            <label>Название<input name="title" required maxlength="160" value="{}"></label>
            <label>Видимость<select name="visibility">
              <option value="private" {}>Личная</option>
              <option value="public" {}>Публичная</option></select></label>
            <input type="hidden" name="expected_revision" value="{}">
            <input type="hidden" name="csrf_token" value="{}">
            <button type="submit">Сохранить</button></form>"#,
            c.id,
            escape_html(&c.title),
            private_selected,
            public_selected,
            c.revision,
            escape_html(csrf)
        )
        .expect("HTML");
        write!(
            html,
            r#"<h2>Найти книгу</h2><form method="get" action="/collections/{}">
            <label>Название книги<input name="q" value="{}" minlength="2" maxlength="80" required></label>
            <button type="submit">Найти</button></form>"#,
            c.id, escape_html(q)
        ).expect("HTML");
        if !candidates.is_empty() {
            write!(
                html,
                r#"<form method="post" action="/collections/{}/books">
                <label>Книга<select name="book_id" required>"#,
                c.id
            )
            .expect("HTML");
            for book in candidates {
                write!(
                    html,
                    r#"<option value="{}">{}</option>"#,
                    book.id,
                    escape_html(&book.title)
                )
                .expect("HTML");
            }
            write!(
                html,
                r#"</select></label>
                <input type="hidden" name="expected_revision" value="{}">
                <input type="hidden" name="csrf_token" value="{}">
                <button type="submit">Добавить</button></form>"#,
                c.revision,
                escape_html(csrf)
            )
            .expect("HTML");
        } else if !q.is_empty() {
            html.push_str("<p>По запросу не найдено доступных книг.</p>");
        }
        html.push_str(r#"<details class="tor-collection-delete"><summary>Удалить коллекцию</summary><p>Коллекция будет скрыта. Сами книги и приобретённые главы не удаляются.</p>"#);
        write!(html,
            "<form method=\"post\" action=\"/collections/{}/delete\">             <input type=\"hidden\" name=\"expected_revision\" value=\"{}\">             <input type=\"hidden\" name=\"csrf_token\" value=\"{}\">             <button type=\"submit\">Удалить подборку</button></form>",
            c.id,c.revision,escape_html(csrf)
        ).expect("HTML");
        html.push_str("</details></details>");
    }
    if let Some(feedback) = feedback {
        html.push_str(r#"<section class="tor-public-panel" id="collection-feedback"><h2>Оценки и обсуждение</h2>"#);
        let average = feedback
            .average_rating
            .map(|avg| format!("{avg:.1} из 5"))
            .unwrap_or_else(|| "Нет оценок".to_owned());
        write!(
            html,
            "<p>{} (оценок: {})</p>",
            escape_html(&average),
            feedback.rating_count
        )
        .expect("HTML");
        if viewer.is_some() {
            write!(
                html,
                r#"<form class="tor-collection-stars" method="post" action="/collections/{}/rate" aria-label="Оценить подборку"><input type="hidden" name="csrf_token" value="{}">"#,
                c.id,
                escape_html(csrf),
            )
            .expect("HTML");
            for score in 1..=5 {
                let selected = feedback.viewer_rating.is_some_and(|rating| score <= rating);
                write!(
                    html,
                    r#"<button type="submit" name="rating" value="{score}" aria-label="Оценить на {score} из 5" aria-pressed="{}" class="tor-collection-star{}">★</button>"#,
                    feedback.viewer_rating == Some(score),
                    if selected { " is-selected" } else { "" },
                )
                .expect("HTML");
            }
            write!(
                html,
                r#"</form>
                <form method="post" action="/collections/{}/comments">
                <label>Комментарий<textarea name="body" maxlength="2000" required></textarea></label>
                <input type="hidden" name="request_key" value="{}">
                <input type="hidden" name="csrf_token" value="{}">
                <button type="submit">Отправить комментарий</button></form>"#,
                c.id,
                generate_session_token(),
                escape_html(csrf)
            )
            .expect("HTML");
        } else {
            html.push_str(r#"<p><a href="/login">Войти, чтобы оценить или оставить комментарий</a></p>"#);
        }
        html.push_str(r#"<ul class="collection-comments">"#);
        for comment in &feedback.comments {
            write!(
                html,
                "<li><strong>{}</strong><p>{}</p>",
                escape_html(&comment.author_name),
                escape_html(&comment.body)
            )
            .expect("HTML");
            if viewer == Some(comment.author_user_id) || viewer == Some(c.owner_user_id) {
                write!(
                    html,
                    r#"<form method="post" action="/collections/{}/comments/{}/delete">
                    <input type="hidden" name="csrf_token" value="{}">
                    <button type="submit">Удалить комментарий</button></form>"#,
                    c.id,
                    comment.id,
                    escape_html(csrf)
                )
                .expect("HTML");
            }
            html.push_str("</li>");
        }
        html.push_str("</ul></section>");
    }
    html.push_str("</div></section>");
    html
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
