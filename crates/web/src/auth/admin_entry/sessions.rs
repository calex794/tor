//! AUTH-04b: exact account lookup and password-confirmed session revocation.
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
use std::fmt::Write;
use tor_accounts::{
    repositories::admin_sessions::{AdminSessionOverview, AdminSessionRevokeError},
    services::security::{session_token_digest, verify_password_for_step_up},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Lookup {
    user_id: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RevokeForm {
    user_id: i64,
    session_id: String,
    current_password: String,
    csrf_token: String,
}

pub(super) fn router() -> Router<AuthState> {
    Router::new().route(
        "/odmen/security/sessions",
        get(page).post(revoke).layer(DefaultBodyLimit::max(4096)),
    )
}

async fn operator(state: &AuthState, headers: &HeaderMap) -> Result<([u8; 32], i64), StatusCode> {
    let token = state
        .cookies
        .session_token(headers)
        .ok_or(StatusCode::UNAUTHORIZED)?;
    let digest = session_token_digest(&token);
    let actor = state
        .accounts
        .session_actor(&digest)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        .ok_or(StatusCode::UNAUTHORIZED)?;
    if !actor.administrator {
        return Err(StatusCode::FORBIDDEN);
    }
    Ok((digest, actor.actor.user_id.get()))
}

fn shell(body: &str, cookies: &[String]) -> Response {
    let mut response = private_response(
        pages::layout(
            "Сеансы пользователей",
            "Управление сеансами через действующую роль администратора.",
            &pages::admin_shell::render(
                "/odmen/security/sessions",
                &format!(
                    r#"<header class="ui-page-header"><div class="ui-page-header__content">
                    <h1 class="ui-page-header__title">Сеансы пользователей</h1>
                    <p class="ui-page-header__text">Поиск активных устройств и отзыв сеансов.</p>
                    </div></header>{body}"#
                ),
            ),
        ),
        cookies,
    );
    response.headers_mut().insert(
        "x-robots-tag",
        HeaderValue::from_static("noindex, nofollow"),
    );
    response
}

fn form(target: i64, session_id: &str, csrf: &str, label: &str, action: &str) -> String {
    let Some(suffix) = action
        .strip_prefix("/odmen/security/sessions")
        .filter(|value| value.is_empty() || value.starts_with('?'))
    else {
        return String::new();
    };
    let suffix = pages::escape_html(suffix);
    format!(
        r#"<form class="admin-form ui-form-panel" method="post" action="/odmen/security/sessions{suffix}">
        <input type="hidden" name="user_id" value="{target}">
        <input type="hidden" name="session_id" value="{}">
        <input type="hidden" name="csrf_token" value="{}">
        <label>Пароль администратора
        <input class="ui-input" type="password" name="current_password" autocomplete="current-password"
               maxlength="512" required></label>
        <button class="ui-button" type="submit">{}</button></form>"#,
        pages::escape_html(session_id),
        pages::escape_html(csrf),
        pages::escape_html(label),
    )
}

fn render_target(target: i64, overview: &AdminSessionOverview, csrf: &str) -> String {
    let mut body = format!(
        "<h2>{} · ID {target}</h2><p>Состояние: {}</p>",
        pages::escape_html(&overview.display_name),
        pages::escape_html(&overview.account_state),
    );
    body.push_str(&render_sessions(
        target,
        overview,
        csrf,
        "/odmen/security/sessions",
        false,
    ));
    body
}

pub(super) fn render_account_sessions(
    target: i64,
    overview: &AdminSessionOverview,
    csrf: &str,
    action: &str,
) -> String {
    render_sessions(target, overview, csrf, action, true)
}

fn render_sessions(
    target: i64,
    overview: &AdminSessionOverview,
    csrf: &str,
    action: &str,
    moscow: bool,
) -> String {
    if overview.sessions.is_empty() {
        return r#"<p class="admin-report-empty">Действующих сеансов нет.</p>"#.to_owned();
    }
    let mut body = String::new();
    body.push_str("<p>Показано до 50 сеансов. Массовый отзыв охватывает все устройства. Новый вход остаётся возможен, если аккаунт не заблокирован.</p>");
    body.push_str(r#"<details class="admin-record"><summary>Завершить все сеансы</summary>"#);
    body.push_str(&form(
        target,
        "all",
        csrf,
        "Завершить все сеансы пользователя",
        action,
    ));
    body.push_str("</details>");
    for session in &overview.sessions {
        let (zone, opened, expires) = if moscow {
            ("МСК", &session.opened_msk, &session.expires_msk)
        } else {
            ("UTC", &session.opened_utc, &session.expires_utc)
        };
        let _ = write!(
            body,
            "<article class=\"admin-record\"><h3>Браузер: {}</h3>
             <div class=\"admin-record__meta\"><p>Вход ({zone}): {}</p><p>Действует до ({zone}): {}</p>
             <p>ID сеанса: <code>{}</code></p></div>
             <details><summary>Действия с сеансом</summary>{}</details></article>",
            pages::escape_html(&session.browser_family),
            pages::escape_html(opened),
            pages::escape_html(expires),
            pages::escape_html(&session.id),
            form(target, &session.id, csrf, "Завершить этот сеанс", action),
        );
    }
    body
}

async fn page(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Query(query): Query<Lookup>,
) -> Response {
    let (digest, actor) = match operator(&state, &headers).await {
        Ok(value) => value,
        Err(status) => return deny(status),
    };
    let target_value = query
        .user_id
        .map_or_else(String::new, |target| target.to_string());
    let mut body = format!(
        r#"<form class="admin-form ui-form-panel" method="get" action="/odmen/security/sessions">
        <label>ID пользователя
        <input class="ui-input" type="number" name="user_id" value="{target_value}" min="1" required></label>
        <button class="ui-button" type="submit">Найти сеансы</button></form>
        <p>Для собственных устройств используйте
        <a href="/me/security/sessions">настройки аккаунта</a>.</p>"#,
    );
    let Some(target) = query.user_id else {
        return shell(&body, &[]);
    };
    if target <= 0 || target == actor {
        return deny(StatusCode::BAD_REQUEST);
    }
    let overview = match state
        .accounts
        .administrator_session_overview(&digest, target)
        .await
    {
        Ok(Some(overview)) => overview,
        Ok(None) => return deny(StatusCode::NOT_FOUND),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
    body.push_str(&render_target(target, &overview, &csrf));
    shell(&body, &cookies)
}

async fn revoke(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Query(query): Query<super::users::registry::Lookup>,
    Form(form): Form<RevokeForm>,
) -> Response {
    let (digest, actor) = match operator(&state, &headers).await {
        Ok(value) => value,
        Err(status) => return deny(status),
    };
    if !state.cookies.same_origin(&headers) || !state.cookies.valid_csrf(&headers, &form.csrf_token)
    {
        return deny(StatusCode::FORBIDDEN);
    }
    if form.user_id <= 0
        || form.user_id == actor
        || form.current_password.is_empty()
        || form.current_password.len() > 512
        || form.session_id.len() > 36
    {
        return deny(StatusCode::BAD_REQUEST);
    }
    let destination = match query.session_return(form.user_id) {
        Ok(destination) => destination,
        Err(status) => return deny(status),
    };
    let key = session_token_digest(&format!("auth:admin-revoke-session:{actor}"));
    match state.accounts.permit_auth_attempt(&key, 8, 600).await {
        Ok(true) => {}
        Ok(false) => return deny(StatusCode::TOO_MANY_REQUESTS),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    }
    let hash = match state.accounts.password_hash_for_user(actor).await {
        Ok(Some(hash)) => hash,
        _ => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let password = form.current_password;
    let proof = match state
        .password_jobs
        .run(move || verify_password_for_step_up(&password, &hash))
        .await
    {
        Ok(Some(proof)) => proof,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(status) => return deny(status),
    };
    let selected = (form.session_id != "all").then_some(form.session_id.as_str());
    match state
        .accounts
        .revoke_administrator_target_sessions(&digest, form.user_id, selected, &proof)
        .await
    {
        Ok(count) => match destination {
            Some(destination) => private_response(Redirect::to(&destination), &[]),
            None => shell(
                &format!(
                    r#"<p>Завершено сеансов: {count}.</p>
                    <p><a href="/odmen/security/sessions?user_id={}">Проверить сеансы пользователя</a></p>"#,
                    form.user_id
                ),
                &[],
            ),
        },
        Err(AdminSessionRevokeError::Denied) => deny(StatusCode::FORBIDDEN),
        Err(AdminSessionRevokeError::InvalidTarget) => deny(StatusCode::BAD_REQUEST),
        Err(AdminSessionRevokeError::StepUpRequired) => deny(StatusCode::UNAUTHORIZED),
        Err(AdminSessionRevokeError::Unavailable) => deny(StatusCode::SERVICE_UNAVAILABLE),
    }
}
