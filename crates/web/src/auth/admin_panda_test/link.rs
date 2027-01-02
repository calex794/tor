//! F56. Only called after the parent handler's live role, Origin and CSRF checks.
use super::{deny, pages, private_response, status, store, AuthState, SettingsForm, Target, PAGE};
use axum::{
    http::{HeaderValue, StatusCode},
    response::{Redirect, Response},
};
use std::time::Duration;
use tor_accounts::services::security::{
    generate_session_token, session_token_digest, verify_password_for_step_up,
};
use zeroize::Zeroizing;

fn enabled() -> bool {
    std::env::var("TOR_PANDA_ADMIN_TEST_CONSUMER_ENABLED").as_deref() == Ok("1")
}

pub(super) fn start_form(csrf: &str) -> String {
    if !enabled() {
        return String::new();
    }
    format!(
        r#"<form method="post" action="/odmen/telegram/admin-test">
<input type="hidden" name="csrf_token" value="{}">
<button class="ui-button" name="action" value="link_issue">Получить код привязки</button>
</form>"#,
        pages::escape_html(csrf)
    )
}

fn render(content: &str) -> Response {
    let html = pages::admin_shell::render(PAGE, content);
    let mut response = private_response(
        pages::layout("Привязка Panda Admin", "Telegram", &html),
        &[],
    );
    response.headers_mut().insert(
        "x-robots-tag",
        HeaderValue::from_static("noindex, nofollow"),
    );
    response
}

pub(super) async fn submit_link(
    state: &AuthState,
    digest: &[u8; 32],
    target: Target,
    form: SettingsForm,
) -> Response {
    if !enabled() {
        return deny(StatusCode::NOT_FOUND);
    }
    if form.binding.is_some()
        || form.channel.is_some()
        || form.category.is_some()
        || form.request.is_some()
    {
        return deny(StatusCode::BAD_REQUEST);
    }
    let job = process(state, digest, target, form);
    match tokio::time::timeout(Duration::from_secs(8), job).await {
        Ok(Ok(response)) => response,
        Ok(Err(code)) => deny(code),
        Err(_) => deny(StatusCode::SERVICE_UNAVAILABLE),
    }
}

async fn process(
    state: &AuthState,
    digest: &[u8; 32],
    target: Target,
    form: SettingsForm,
) -> Result<Response, StatusCode> {
    let service = store(state);
    let csrf = pages::escape_html(&form.csrf_token);
    let bot = target.bot();
    let chat = target.chat();
    let bad = StatusCode::BAD_REQUEST;
    let unavailable = StatusCode::SERVICE_UNAVAILABLE;
    if form.action == "link_issue" {
        if form.challenge.is_some() || form.password.is_some() || form.candidate.is_some() {
            return Err(bad);
        }
        let secret = Zeroizing::new(generate_session_token());
        let hash = session_token_digest(&secret);
        let id = service
            .issue_link(digest, target, &hash)
            .await
            .map_err(status)?;
        let token = secret.as_str();
        return Ok(render(&format!(
            r#"<section class="section"><div class="container">
<h1>Привязка Panda Admin</h1>
<p>В течение 10 минут отправьте две команды по очереди в личный чат с тестовым ботом ID {bot}. Никому не передавайте код.</p>
<pre>/start panda_link_{token}</pre>
<pre>/confirm_link {token}</pre>
<form method="post" action="/odmen/telegram/admin-test">
<input type="hidden" name="csrf_token" value="{csrf}">
<input type="hidden" name="challenge" value="{id}">
<button class="ui-button" name="action" value="link_review">Проверить ответы</button>
</form></div></section>"#
        )));
    }
    let id = form.challenge.ok_or(bad)?;
    let actor = service
        .review_link(digest, target, &id)
        .await
        .map_err(status)?;
    if form.action == "link_review" && form.password.is_none() && form.candidate.is_none() {
        return Ok(render(&format!(
            r#"<section class="section"><div class="container">
<h1>Подтверждение привязки</h1>
<p>Аккаунт TOR {actor} · Telegram ID {chat} · тестовый бот {bot}</p>
<form method="post" action="/odmen/telegram/admin-test">
<input type="hidden" name="csrf_token" value="{csrf}">
<input type="hidden" name="challenge" value="{id}">
<input type="hidden" name="candidate" value="{chat}">
<label>Текущий пароль TOR <input type="password" name="password" autocomplete="current-password" required></label>
<button class="ui-button" name="action" value="link_confirm">Подтвердить привязку</button>
</form></div></section>"#
        )));
    }
    if form.action != "link_confirm" || form.candidate != Some(chat) {
        return Err(bad);
    }
    let password = Zeroizing::new(form.password.ok_or(bad)?);
    let key = session_token_digest(&format!("auth:panda-admin-link:{actor}"));
    let accounts = &state.accounts;
    if !accounts
        .permit_auth_attempt(&key, 8, 600)
        .await
        .map_err(|_| unavailable)?
    {
        return Err(StatusCode::TOO_MANY_REQUESTS);
    }
    let hash = accounts
        .password_hash_for_user(actor)
        .await
        .map_err(|_| unavailable)?
        .ok_or(StatusCode::FORBIDDEN)?;
    let verified = state
        .password_jobs
        .run(move || verify_password_for_step_up(&password, &hash))
        .await?
        .ok_or(StatusCode::FORBIDDEN)?;
    let proof = accounts
        .issue_panda_admin_test_link_step_up(actor, digest, &verified, bot, &id, chat)
        .await
        .map_err(|_| StatusCode::CONFLICT)?;
    let proof = Zeroizing::new(proof);
    accounts
        .confirm_panda_admin_test_link(digest, &proof, bot, &id, chat)
        .await
        .map_err(|_| unavailable)?
        .ok_or(StatusCode::CONFLICT)?;
    let _ = accounts.clear_auth_attempt(&key).await;
    Ok(private_response(Redirect::to(PAGE), &[]))
}
