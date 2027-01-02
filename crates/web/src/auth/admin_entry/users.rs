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
use tor_accounts::{
    repositories::{
        admin_users::AdminUsersError, book_creation_permission::BookCreationPermissionError,
    },
    services::security::session_token_digest,
};

#[path = "users/books.rs"]
mod books;
#[path = "users/finance.rs"]
mod finance;
#[path = "users/history.rs"]
mod history;
#[path = "users/messages.rs"]
mod messages;
#[path = "users/registry.rs"]
pub(super) mod registry;
#[path = "users/support.rs"]
mod support;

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

fn shell(body: &str, cookies: &[String], attention: Option<i64>) -> Response {
    let mut response = private_response(
        pages::layout(
            "Пользователи",
            "Администрирование пользователей.",
            &pages::admin_shell::render_support_workspace("/odmen/users", body, attention),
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
    Query(query): Query<registry::Lookup>,
) -> Response {
    let digest = match administrator(&state, &headers).await {
        Ok(value) => value,
        Err(status) => return deny(status),
    };
    let tab = match query.tab() {
        Ok(tab) => tab,
        Err(status) => return deny(status),
    };
    let filters = match query.filters() {
        Ok(filters) => filters,
        Err(status) => return deny(status),
    };
    let result = match state.accounts.administrator_users(&digest, filters).await {
        Ok(result) => result,
        Err(AdminUsersError::Invalid) => return deny(StatusCode::BAD_REQUEST),
        Err(AdminUsersError::Denied) => return deny(StatusCode::FORBIDDEN),
        Err(AdminUsersError::Unavailable) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    if tab == "list" {
        let attention = support::attention(&state, &digest).await;
        if let Err(status) = administrator(&state, &headers).await {
            return deny(status);
        }
        return shell(&registry::render_list(&result, &query), &[], attention);
    }
    let Some(row) = result.rows.first() else {
        return deny(StatusCode::NOT_FOUND);
    };
    let target = row.id;
    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
    let mut attention = None;
    let tab_content = match tab {
        "books" => {
            let (before, after) = match query.book_cursors() {
                Ok(cursors) => cursors,
                Err(status) => return deny(status),
            };
            let books = match state
                .accounts
                .administrator_owned_books(&digest, target, before, after)
                .await
            {
                Ok(books) => books,
                Err(AdminUsersError::Invalid) => return deny(StatusCode::BAD_REQUEST),
                Err(AdminUsersError::Denied) => return deny(StatusCode::FORBIDDEN),
                Err(AdminUsersError::Unavailable) => return deny(StatusCode::SERVICE_UNAVAILABLE),
            };
            books::render(&books, &query, target)
        }
        "messages" => {
            match messages::render(&state, &digest, &query, target).await {
                Ok(content) => content,
                Err(status) => return deny(status),
            }
        }
        "finance" => {
            match finance::render(&state, &digest, &query, target, &csrf).await {
                Ok(content) => content,
                Err(status) => return deny(status),
            }
        }
        "history" => {
            match history::render(&state, &digest, &query, target).await {
                Ok(content) => content,
                Err(status) => return deny(status),
            }
        }
        "support" => {
            match support::account_inbox(&state, &digest, target).await {
                Ok((content, count)) => {
                    attention = Some(count);
                    content
                }
                Err(status) => return deny(status),
            }
        }
        "sessions" if target == result.actor => {
            r#"<p>Собственные сеансы доступны в <a href="/me/security/sessions">настройках аккаунта</a>.</p>"#.to_owned()
        }
        "sessions" => {
            let overview = match state
                .accounts
                .administrator_session_overview(&digest, target)
                .await
            {
                Ok(Some(overview)) => overview,
                Ok(None) => return deny(StatusCode::NOT_FOUND),
                Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
            };
            let action = query.session_action(target);
            super::sessions::render_account_sessions(target, &overview, &csrf, &action)
        }
        _ => String::new(),
    };
    if attention.is_none() {
        attention = support::attention(&state, &digest).await;
    }
    if let Err(status) = administrator(&state, &headers).await {
        return deny(status);
    }
    shell(
        &registry::render_account(row, &query, tab, &csrf, &tab_content),
        &cookies,
        attention,
    )
}

async fn save(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Query(query): Query<registry::Lookup>,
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
    let destination = match query.permission_return(form.user_id) {
        Ok(destination) => destination,
        Err(status) => return deny(status),
    };
    match state
        .accounts
        .set_book_creation_permission(&digest, form.user_id, form.expected, enabled)
        .await
    {
        Ok(()) => private_response(Redirect::to(&destination), &[]),
        Err(BookCreationPermissionError::Denied) => deny(StatusCode::FORBIDDEN),
        Err(BookCreationPermissionError::Missing) => deny(StatusCode::NOT_FOUND),
        Err(BookCreationPermissionError::Conflict) => deny(StatusCode::CONFLICT),
        Err(BookCreationPermissionError::Unavailable) => deny(StatusCode::SERVICE_UNAVAILABLE),
    }
}
