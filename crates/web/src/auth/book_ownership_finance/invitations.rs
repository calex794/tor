//! S030. Search only renders candidates. Invitations and decisions require POST.
use super::{deny, pages, private_response, session_user, transfer_error, AuthState};
use axum::{
    extract::{Form, Path, State},
    http::{HeaderMap, StatusCode},
    response::{Redirect, Response},
};
use serde::Deserialize;
use std::fmt::Write;
use tor_books::repositories::book_members::PgBookMembers;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Decision {
    action: String,
    csrf_token: String,
    recipient: Option<i64>,
    epoch: Option<i64>,
    invitation: Option<i64>,
}

pub(super) async fn submit(
    State(state): State<AuthState>,
    Path(book): Path<i64>,
    headers: HeaderMap,
    Form(form): Form<Decision>,
) -> Response {
    if !state.cookies.same_origin(&headers) || !state.cookies.valid_csrf(&headers, &form.csrf_token)
    {
        return deny(StatusCode::FORBIDDEN);
    }
    let user = match session_user(&state, &headers).await {
        Ok(Some(user)) => user,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(status) => return deny(status),
    };
    let store = PgBookMembers::new(state.accounts.pool().clone());
    let action = form.action.as_str();
    let result = match (action, form.recipient, form.epoch, form.invitation) {
        ("invite", Some(target), Some(epoch), None) => {
            store.invite_translator(user, book, target, epoch).await
        }
        ("accept" | "decline", None, None, Some(id)) => {
            store
                .decide_translator(user, book, id, action == "accept")
                .await
        }
        ("cancel", None, None, Some(id)) => store.cancel_translator(user, book, id).await,
        _ => return deny(StatusCode::BAD_REQUEST),
    };
    if let Err(error) = result {
        return deny(transfer_error(error));
    }
    let url = match action {
        "invite" | "cancel" => format!("/me/books/{book}/settings?tab=team"),
        "accept" => format!("/books/{book}"),
        _ => "/notifications".to_owned(),
    };
    private_response(Redirect::to(&url), &[])
}

pub(in crate::auth) async fn picker(
    state: &AuthState,
    actor: i64,
    book: i64,
    epoch: i64,
    csrf: &str,
    search: Option<&str>,
) -> Result<String, StatusCode> {
    let store = PgBookMembers::new(state.accounts.pool().clone());
    let csrf = pages::escape_html(csrf);
    let query = pages::escape_html(search.unwrap_or_default());
    let open = if search.is_some() { " open" } else { "" };
    let mut html = format!(
        r#"<details class="bp-invite"{open}><summary>+ Добавить участника</summary>
        <form class="auth-form bp-invite-search" action="/me/books/{book}/settings" method="get">
        <input type="hidden" name="tab" value="team">
        <label class="bp-float-field"><input class="ui-input" type="search" name="participant"
          value="{query}" autocomplete="off" maxlength="80" placeholder=" " required>
        <span>Ник или ID аккаунта</span></label>
        <button class="ui-button" type="submit">Найти</button></form>"#
    );
    if let Some(term) = search {
        let rows = store
            .translator_candidates(actor, book, term)
            .await
            .map_err(transfer_error)?;
        if rows.is_empty() {
            html.push_str("<p>Нет доступных участников с таким ником или ID.</p>");
        }
        for (target, name) in rows {
            write!(
                html,
                r#"<form class="bp-promo-row" method="post" action="/me/books/{book}/settings/ownership">
                <input type="hidden" name="csrf_token" value="{csrf}">
                <input type="hidden" name="recipient" value="{target}">
                <input type="hidden" name="epoch" value="{epoch}">
                <span>{} · №{target}</span>
                <button class="ui-button" name="action" value="invite">Пригласить</button></form>"#,
                pages::escape_html(&name)
            )
            .expect("String");
        }
    }
    html.push_str("</details>");
    for (id, recipient) in store
        .pending_translators(actor, book)
        .await
        .map_err(transfer_error)?
    {
        write!(
            html,
            r#"<form class="bp-promo-row" method="post" action="/me/books/{book}/settings/ownership">
            <span>Приглашение №{recipient} ожидает ответа</span>
            <input type="hidden" name="csrf_token" value="{csrf}">
            <input type="hidden" name="invitation" value="{id}">
            <button class="ui-button ui-button--ghost" name="action" value="cancel">Отозвать</button></form>"#
        )
        .expect("String");
    }
    Ok(html)
}

pub(in crate::auth) async fn inbox(
    state: &AuthState,
    actor: i64,
    csrf: &str,
) -> Result<String, StatusCode> {
    let rows = PgBookMembers::new(state.accounts.pool().clone())
        .translator_inbox(actor)
        .await
        .map_err(transfer_error)?;
    let mut html = String::new();
    for (id, book, owner) in rows {
        write!(
            html,
            r#"<form class="notification-card" method="post" action="/me/books/{book}/settings/ownership">
            <input type="hidden" name="csrf_token" value="{csrf}">
            <input type="hidden" name="invitation" value="{id}">
            <p>Пользователь №{owner} приглашает вас переводить книгу №{book}. Начальная доля — 0%.</p>
            <div class="ui-form-actions">
            <button class="ui-button" name="action" value="accept">Принять</button>
            <button class="ui-button ui-button--ghost" name="action" value="decline">Отклонить</button>
            </div></form>"#
        )
        .expect("String");
    }
    Ok(html)
}
