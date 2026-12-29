//! Account-owned email confirmation. GET is inert; automatic POST needs
//! the matching live session, manual POST may use the mailbox proof.
use super::{login_limiter, session_user, AuthState};
use crate::{
    auth_cookies::{private_response, valid_token},
    pages::escape_html,
};
use axum::{
    extract::{rejection::FormRejection, ConnectInfo, Form, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{Html, IntoResponse, Redirect, Response},
};
use serde::Deserialize;
use std::fmt::Write as _;
use std::net::SocketAddr;
use tor_accounts::{
    repositories::RegistrationEmailState, services::security::session_token_digest,
};
use tor_contracts::auth::UserId;
use zeroize::Zeroizing;

#[derive(Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum ConfirmationMode {
    Automatic,
    Manual,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ConfirmForm {
    token: String,
    csrf_token: String,
    mode: ConfirmationMode,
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
<link rel="stylesheet" href="/assets/site-ui.css">
</head><body><main class="section auth-section"><div class="container">
<div class="auth-card"><h1>Подтверждение электронной почты</h1>{content}</div>
</div></main></body></html>"#
    ))
}

fn form_page(csrf: &str) -> Html<String> {
    document(&format!(
        r#"<p>Подтвердите адрес вашей учётной записи.</p>
<p id="email-confirm-status" role="status">При необходимости введите код из письма вручную.</p>
<form id="email-confirm-form" class="auth-form" method="post" action="/confirm-email">
<input type="hidden" name="csrf_token" value="{}">
<input type="hidden" name="mode" value="manual">
<label for="email-proof">Код из письма</label>
<input id="email-proof" name="token" type="password" autocomplete="off" minlength="43" maxlength="43" required>
<button class="button" type="submit">Подтвердить почту</button></form>
<div id="email-confirm-help">
<p>На другом устройстве нажмите «Подтвердить почту». Это не выполнит вход в аккаунт.</p>
<p>Ссылка устарела? Войдите в свой аккаунт и <a href="/me#account-email-status">проверьте, можно ли запросить новое письмо</a>.</p>
</div>
<p id="email-confirm-next" hidden><a href="/me">Личный кабинет</a> · <a href="/login">Войти</a></p>
<script src="/assets/account-email-confirm.js" defer></script>"#,
        escape_html(csrf)
    ))
}

fn response(result: impl IntoResponse, cookies: &[String]) -> Response {
    let mut reply = private_response(result, cookies);
    reply.headers_mut().insert(
        "content-security-policy",
        HeaderValue::from_static(
            "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'",
        ),
    );
    reply.headers_mut().insert(
        "x-robots-tag",
        HeaderValue::from_static("noindex, nofollow"),
    );
    reply
}

pub(super) async fn script() -> Response {
    response(
        (
            [(
                header::CONTENT_TYPE,
                "application/javascript; charset=utf-8",
            )],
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
            document(
                r#"<p>Ссылка недействительна, уже использована или устарела. Проверьте, что вы вошли в нужный аккаунт.</p>
<p><a href="/me#account-email-status">Проверить адрес и возможность повторной отправки</a></p>
<p><a href="/confirm-email">Ввести другой код</a></p>"#,
            ),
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
    if !state.cookies.same_origin(&headers) || !state.cookies.valid_csrf(&headers, &form.csrf_token)
    {
        return response(StatusCode::FORBIDDEN, &[]);
    }
    let actor = match session_user(&state, &headers).await {
        Ok(actor) => actor,
        Err(status) => return response(status, &[]),
    };
    // A mail scanner may run the fragment script. Automatic mode must
    // never fall back to bearer-only confirmation.
    if form.mode == ConfirmationMode::Automatic && actor.is_none() {
        return response(StatusCode::UNAUTHORIZED, &[]);
    }
    if !valid_token(token.as_str()) {
        return invalid_proof();
    }
    let digest = session_token_digest(token.as_str());
    let result = if let Some(actor) = actor {
        let Ok(actor) = UserId::new(actor) else {
            return response(StatusCode::UNAUTHORIZED, &[]);
        };
        let Some(session) = state.cookies.session_token(&headers) else {
            return response(StatusCode::UNAUTHORIZED, &[]);
        };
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
        // Both modes respect an existing live session's owner.
        state
            .accounts
            .consume_email_ownership_proof(actor, &session_token_digest(&session), &digest)
            .await
    } else {
        if form.mode != ConfirmationMode::Manual {
            return response(StatusCode::UNAUTHORIZED, &[]);
        }
        if let Err(status) =
            login_limiter::limit_anonymous_email_confirmation(&state, &headers, peer).await
        {
            return response(status, &[]);
        }
        state
            .accounts
            .consume_email_ownership_by_token(&digest)
            .await
    };
    match result {
        Ok(true) if form.mode == ConfirmationMode::Automatic => response(StatusCode::NO_CONTENT, &[]),
        Ok(true) => response(
            document("<p role=\"status\">Адрес электронной почты подтверждён.</p><p><a href=\"/me\">Личный кабинет</a> · <a href=\"/login\">Войти</a></p>"),
            &[],
        ),
        Ok(false) => invalid_proof(),
        Err(_) => response(StatusCode::SERVICE_UNAVAILABLE, &[]),
    }
}

// The account page and POST share the exact default-off runtime selections.
// Availability is not proof that the operator has activated SMTP delivery.
pub(super) fn resend_available(state: &AuthState) -> bool {
    state.reset_queue.is_some()
        && std::env::var("TOR_MAIL_DISPATCH_WORKER_ENABLED").as_deref() == Ok("1")
        && std::env::var("TOR_MAIL_CAPTURE_REGISTRATION").as_deref() == Ok("1")
        && std::env::var("TOR_MAIL_REGISTRATION_DISPATCH_ENABLED").as_deref() == Ok("1")
}

pub(super) fn account_markup(
    status: RegistrationEmailState,
    available: bool,
    csrf: &str,
) -> String {
    use RegistrationEmailState::*;
    if status == Verified {
        return "<p id=\"account-email-status\">Электронная почта подтверждена.</p>".to_owned();
    }
    let message = match status {
        CodeActive => "Код уже создан. Проверьте входящие и спам. Повторный запрос доступен после истечения срока кода (30 минут).",
        Waiting => "Запрос принят. Отправка ещё не подтверждена. Повторный запрос не ранее чем через 2 минуты.",
        Ready if available => "Можно запросить письмо. Не более трёх отправок на адрес за 24 часа.",
        Ready => "Отправка писем временно недоступна.",
        Verified => unreachable!(),
    };
    let mut html = format!(
        "<div id=\"account-email-status\"><p>Электронная почта не подтверждена.</p>\
         <p role=\"status\">{message}</p><p><a href=\"/confirm-email\">Ввести код из письма</a></p>"
    );
    if status == Ready && available {
        write!(
            html,
            "<form method=\"post\" action=\"/me/email-confirmation/resend\">\
             <input type=\"hidden\" name=\"csrf_token\" value=\"{}\">\
             <button class=\"button button--small\" type=\"submit\">Отправить письмо повторно</button></form>",
            escape_html(csrf),
        )
        .expect("String");
    }
    html.push_str("</div>");
    html
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ResendForm {
    csrf_token: String,
}

pub(super) async fn resend(
    State(state): State<AuthState>,
    peer: ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    form: Result<Form<ResendForm>, FormRejection>,
) -> Response {
    let Ok(Form(form)) = form else {
        return response(StatusCode::UNPROCESSABLE_ENTITY, &[]);
    };
    if !state.cookies.same_origin(&headers) || !state.cookies.valid_csrf(&headers, &form.csrf_token)
    {
        return response(StatusCode::FORBIDDEN, &[]);
    }
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return response(StatusCode::UNAUTHORIZED, &[]),
        Err(status) => return response(status, &[]),
    };
    let Ok(actor) = UserId::new(actor) else {
        return response(StatusCode::UNAUTHORIZED, &[]);
    };
    let Some(session) = state.cookies.session_token(&headers) else {
        return response(StatusCode::UNAUTHORIZED, &[]);
    };
    let ip = login_limiter::verified_client_ip(peer.0.ip(), &headers);
    if let Err(status) = login_limiter::limit(
        &state,
        "email-confirm-resend",
        &actor.get().to_string(),
        &headers,
        peer,
    )
    .await
    {
        return response(status, &[]);
    }
    match state.accounts.registration_email_state(actor).await {
        Ok(Some(RegistrationEmailState::Ready)) => {}
        Ok(Some(RegistrationEmailState::Verified)) => return response(StatusCode::CONFLICT, &[]),
        Ok(Some(_)) => return response(StatusCode::TOO_MANY_REQUESTS, &[]),
        Ok(None) => return response(StatusCode::UNAUTHORIZED, &[]),
        Err(_) => return response(StatusCode::SERVICE_UNAVAILABLE, &[]),
    }
    if !resend_available(&state) {
        return response(StatusCode::SERVICE_UNAVAILABLE, &[]);
    }
    let Some(queue) = state.reset_queue.as_ref() else {
        return response(StatusCode::SERVICE_UNAVAILABLE, &[]);
    };
    let Some(_permit) = queue.reserve() else {
        return response(StatusCode::TOO_MANY_REQUESTS, &[]);
    };
    let candidate = match state.accounts.mailbox_candidate(actor).await {
        Ok(Some(candidate)) => candidate,
        Ok(None) => return response(StatusCode::UNPROCESSABLE_ENTITY, &[]),
        Err(_) => return response(StatusCode::SERVICE_UNAVAILABLE, &[]),
    };
    let Some(source) = super::registration_mail::capture(candidate.transport_address(), ip) else {
        return response(StatusCode::SERVICE_UNAVAILABLE, &[]);
    };
    // This transaction rechecks the live session, revision, proof and
    // cooldown under account lock. A stale page cannot authorize a request.
    let resent = state
        .accounts
        .request_registration_resend(actor, &session_token_digest(&session), &candidate, source)
        .await;
    match resent {
        Ok(Some(_)) => response(Redirect::to("/me"), &[]),
        Ok(None) => response(StatusCode::CONFLICT, &[]),
        Err(_) => response(StatusCode::SERVICE_UNAVAILABLE, &[]),
    }
}

#[cfg(test)]
mod resend_markup_tests {
    use super::*;
    use RegistrationEmailState::*;

    #[test]
    fn only_ready_unverified_account_has_resend_form() {
        for available in [false, true] {
            for status in [Verified, CodeActive, Waiting, Ready] {
                let html = account_markup(status, available, "fixture<&");
                let enabled = status == Ready && available;
                assert_eq!(
                    html.contains("action=\"/me/email-confirmation/resend\""),
                    enabled
                );
                assert_eq!(html.contains("Отправить письмо повторно"), enabled);
                if status == Verified {
                    assert!(!html.contains("/confirm-email"));
                    assert!(html.contains("Электронная почта подтверждена."));
                }
                if enabled {
                    assert!(html.contains("fixture&lt;&amp;"));
                    assert!(!html.contains("fixture<&"));
                }
            }
        }
    }
}
