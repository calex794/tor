//! Account-owned email confirmation. GET is inert even on cross-site
//! navigation with Strict session cookies; only an explicit POST can verify.
use super::{login_limiter, session_user, AuthState};
use crate::{
    auth_cookies::{private_response, valid_token},
    pages::escape_html,
};
use axum::{
    extract::{rejection::FormRejection, ConnectInfo, Form, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{Html, IntoResponse, Response},
};
use serde::Deserialize;
use std::net::SocketAddr;
use tor_accounts::services::security::session_token_digest;
use tor_contracts::auth::UserId;
use zeroize::Zeroizing;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ConfirmForm {
    token: String,
    csrf_token: String,
}

fn document(content: &str) -> Html<String> {
    // Deliberately avoid the general page shell: no analytics, appearance,
    // support, header or recommendation script may read the proof fragment.
    Html(format!(
        r#"<!doctype html><html lang="ru"><head>
<meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<meta name="robots" content="noindex,nofollow"><meta name="color-scheme" content="light dark">
<title>Подтверждение почты · NEwBOO</title>
<link rel="stylesheet" href="/assets/site.css">
<link rel="stylesheet" href="/assets/newboo.css">
</head><body><main class="section auth-section"><div class="container">
<div class="auth-card"><h1>Подтверждение электронной почты</h1>{content}</div>
</div></main></body></html>"#
    ))
}

fn form_page(csrf: &str) -> Html<String> {
    document(&format!(
        r#"<p>Подтвердите адрес вашей учётной записи.</p>
<form class="auth-form" method="post" action="/confirm-email">
<input type="hidden" name="csrf_token" value="{}">
<label for="email-proof">Код из письма</label>
<input id="email-proof" name="token" type="password" autocomplete="off" minlength="43" maxlength="43" required>
<button class="button" type="submit">Подтвердить почту</button></form>
<p>Если вы не вошли в учётную запись, <a href="/login">войдите</a> и снова откройте ссылку из письма.</p>
<script src="/assets/account-email-confirm.js" defer></script>"#,
        escape_html(csrf)
    ))
}

fn response(result: impl IntoResponse, cookies: &[String]) -> Response {
    let mut reply = private_response(result, cookies);
    reply.headers_mut().insert(
        "content-security-policy",
        HeaderValue::from_static(
            "default-src 'none'; script-src 'self'; style-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'",
        ),
    );
    reply
        .headers_mut()
        .insert("x-robots-tag", HeaderValue::from_static("noindex, nofollow"));
    reply
}

pub(super) async fn script() -> Response {
    response(
        (
            [(header::CONTENT_TYPE, "application/javascript; charset=utf-8")],
            include_str!("../../assets/account-email-confirm.js"),
        ),
        &[],
    )
}

pub(super) async fn page(State(state): State<AuthState>, headers: HeaderMap) -> Response {
    // Strict cookies are intentionally not relaxed for an email-link GET.
    // The form is inert and contains no account data. Its same-origin POST
    // receives the live session cookie if the browser is already logged in.
    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
    response(form_page(&csrf), &cookies)
}

fn invalid_proof() -> Response {
    response(
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            document("<p>Ссылка недействительна или устарела. Проверьте, что вы вошли в нужную учётную запись.</p><p><a href=\"/me\">Личный кабинет</a></p>"),
        ),
        &[],
    )
}

pub(super) async fn confirm(
    State(state): State<AuthState>,
    peer: ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    form: Result<Form<ConfirmForm>, FormRejection>,
) -> Response {
    // Do not echo extractor error text, token or account information.
    let Ok(Form(form)) = form else {
        return invalid_proof();
    };
    let token = Zeroizing::new(form.token);
    if !state.cookies.same_origin(&headers)
        || !state.cookies.valid_csrf(&headers, &form.csrf_token)
    {
        return response(StatusCode::FORBIDDEN, &[]);
    }
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => {
            return response(
                (
                    StatusCode::UNAUTHORIZED,
                    document("<p>Войдите в свою учётную запись, затем снова откройте ссылку из письма.</p><p><a href=\"/login\">Войти</a></p>"),
                ),
                &[],
            )
        }
        Err(status) => return response(status, &[]),
    };
    let Ok(actor) = UserId::new(actor) else {
        return response(StatusCode::UNAUTHORIZED, &[]);
    };
    let Some(session) = state.cookies.session_token(&headers) else {
        return response(StatusCode::UNAUTHORIZED, &[]);
    };
    // Per-account and trusted-peer limits apply independently of proof
    // validity. Never use attacker-selected proof strings as rate keys.
    if let Err(status) = login_limiter::limit(
        &state,
        "email-confirm",
        &actor.get().to_string(),
        &headers,
        peer,
    )
    .await
    {
        return response(status, &[]);
    }
    if !valid_token(token.as_str()) {
        return invalid_proof();
    }
    match state
        .accounts
        .consume_email_ownership_proof(
            actor,
            &session_token_digest(&session),
            &session_token_digest(token.as_str()),
        )
        .await
    {
        Ok(true) => response(
            document("<p role=\"status\">Адрес электронной почты подтверждён.</p><p><a href=\"/me\">Личный кабинет</a></p>"),
            &[],
        ),
        Ok(false) => invalid_proof(),
        Err(_) => response(StatusCode::SERVICE_UNAVAILABLE, &[]),
    }
}
