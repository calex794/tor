//! BOOK-CREATE-PERMISSION-01: administrator-controlled account permission.
use super::super::AuthState;
use crate::{
    auth_cookies::{deny, private_response},
    pages,
};
use axum::{
    extract::{DefaultBodyLimit, Form, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode},
    response::{Redirect, Response},
    routing::get,
    Router,
};
use serde::Deserialize;
use std::fmt::Write as _;
use tor_accounts::{
    repositories::book_creation_permission::BookCreationPermissionError,
    services::security::session_token_digest,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Lookup {
    q: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PermissionForm {
    user_id: i64,
    expected: bool,
    enabled: Option<String>,
    csrf_token: String,
}

pub(super) fn router() -> Router<AuthState> {
    Router::new().route(
        "/odmen/users",
        get(page).post(save).layer(DefaultBodyLimit::max(4096)),
    )
}

async fn administrator(state: &AuthState, headers: &HeaderMap) -> Result<[u8; 32], StatusCode> {
    let token = state
        .cookies
        .session_token(headers)
        .ok_or(StatusCode::UNAUTHORIZED)?;
    let digest = session_token_digest(&token);
    let verified = state
        .accounts
        .session_actor(&digest)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        .ok_or(StatusCode::UNAUTHORIZED)?;
    if !verified.administrator {
        return Err(StatusCode::FORBIDDEN);
    }
    Ok(digest)
}

fn shell(body: &str, cookies: &[String]) -> Response {
    let mut response = private_response(
        pages::layout(
            "Пользователи",
            "Управление разрешением на создание книг.",
            &pages::admin_shell::render("/odmen/users", body),
        ),
        cookies,
    );
    response.headers_mut().insert(
        "x-robots-tag",
        HeaderValue::from_static("noindex, nofollow"),
    );
    response
}

async fn page(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Query(query): Query<Lookup>,
) -> Response {
    let digest = match administrator(&state, &headers).await {
        Ok(value) => value,
        Err(status) => return deny(status),
    };
    let q = query.q.as_deref().unwrap_or("").trim();
    if q.chars().count() > 80 {
        return deny(StatusCode::BAD_REQUEST);
    }
    let mut body = format!(
        r#"<header class="ui-page-header"><div class="ui-page-header__content">
        <h1 class="ui-page-header__title">Пользователи</h1>
        <p class="ui-page-header__text">Пользователям разрешение на создание новых книг выдаётся индивидуально. Администраторы имеют его автоматически.</p>
        </div></header>
        <form class="admin-form ui-form-panel" method="get" action="/odmen/users">
        <label>ID или точный ник пользователя
        <input class="ui-input" type="search" name="q" value="{}" maxlength="80" required></label>
        <button class="ui-button" type="submit">Найти</button></form>"#,
        pages::escape_html(q),
    );
    if q.is_empty() {
        return shell(&body, &[]);
    }
    let accounts = match state
        .accounts
        .search_book_creation_accounts(&digest, q)
        .await
    {
        Ok(accounts) => accounts,
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    if let Err(status) = administrator(&state, &headers).await {
        return deny(status);
    }
    if accounts.is_empty() {
        body.push_str(r#"<p class="admin-report-empty">Пользователи не найдены.</p>"#);
        return shell(&body, &[]);
    }
    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
    let csrf = pages::escape_html(&csrf);
    for account in accounts {
        if account.administrator {
            write!(
                body,
                r#"<article class="admin-record"><h2>{} · ID {}</h2>
                <p>Создание книг: разрешено администратору автоматически.
                Состояние аккаунта: {}</p></article>"#,
                pages::escape_html(&account.display_name),
                account.id,
                pages::escape_html(&account.account_state),
            )
            .expect("String");
            continue;
        }
        let checked = if account.can_create_books {
            " checked"
        } else {
            ""
        };
        let status = if account.can_create_books {
            "Разрешено"
        } else {
            "Запрещено"
        };
        write!(
            body,
            r#"<article class="admin-record"><h2>{name} · ID {id}</h2>
            <p>Создание книг: {status} · Состояние аккаунта: {state}</p>
            <form class="admin-form ui-form-panel" method="post" action="/odmen/users">
            <input type="hidden" name="csrf_token" value="{csrf}">
            <input type="hidden" name="user_id" value="{id}">
            <input type="hidden" name="expected" value="{expected}">
            <label class="ui-check-row"><input type="checkbox" name="enabled" value="1"{checked}>
            <span>Разрешить создание книг</span></label>
            <button class="ui-button" type="submit">Сохранить</button></form></article>"#,
            name = pages::escape_html(&account.display_name),
            id = account.id,
            state = pages::escape_html(&account.account_state),
            expected = account.can_create_books,
        )
        .expect("String");
    }
    shell(&body, &cookies)
}

async fn save(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Form(form): Form<PermissionForm>,
) -> Response {
    let digest = match administrator(&state, &headers).await {
        Ok(value) => value,
        Err(status) => return deny(status),
    };
    if !state.cookies.same_origin(&headers) || !state.cookies.valid_csrf(&headers, &form.csrf_token)
    {
        return deny(StatusCode::FORBIDDEN);
    }
    let enabled = match form.enabled.as_deref() {
        None => false,
        Some("1") => true,
        _ => return deny(StatusCode::BAD_REQUEST),
    };
    if form.user_id <= 0 {
        return deny(StatusCode::BAD_REQUEST);
    }
    match state
        .accounts
        .set_book_creation_permission(&digest, form.user_id, form.expected, enabled)
        .await
    {
        Ok(()) => private_response(
            Redirect::to(&format!("/odmen/users?q={}", form.user_id)),
            &[],
        ),
        Err(BookCreationPermissionError::Denied) => deny(StatusCode::FORBIDDEN),
        Err(BookCreationPermissionError::Missing) => deny(StatusCode::NOT_FOUND),
        Err(BookCreationPermissionError::Conflict) => deny(StatusCode::CONFLICT),
        Err(BookCreationPermissionError::Unavailable) => deny(StatusCode::SERVICE_UNAVAILABLE),
    }
}
