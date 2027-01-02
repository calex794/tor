//! ADMIN-TG-001 / F60: isolated administrator test page, default off.
use super::AuthState;
use crate::{
    auth_cookies::{deny, private_response},
    pages,
};
use axum::{
    extract::{DefaultBodyLimit, Form, State},
    http::{HeaderMap, HeaderValue, StatusCode},
    response::{Redirect, Response},
    routing::get,
    Router,
};
use serde::Deserialize;
use std::time::Duration;
use tor_accounts::services::security::session_token_digest;
use tor_ingest::{
    domain::{
        panda_admin_test::{Action, Mode, Revisions, Target, View, TEST_TEXT},
        panda_inbox::InboxError,
    },
    repositories::panda_admin_test::PgPandaAdminTest,
    services::panda_admin_test::PandaAdminTest,
};

mod link;

const PAGE: &str = "/odmen/telegram/admin-test";

pub(super) fn router() -> Router<AuthState> {
    Router::new()
        .route("/odmen/telegram/admin-test", get(page).post(submit))
        .layer(DefaultBodyLimit::max(4096))
}

pub(crate) fn configured_target() -> Option<Target> {
    if std::env::var("TOR_PANDA_ADMIN_TEST_WEB_ENABLED").as_deref() != Ok("1") {
        return None;
    }
    Target::new(
        std::env::var("TOR_PANDA_ADMIN_TEST_WEB_BOT_ID")
            .ok()?
            .parse()
            .ok()?,
        std::env::var("TOR_PANDA_ADMIN_TEST_WEB_CHAT_ID")
            .ok()?
            .parse()
            .ok()?,
    )
    .ok()
}

async fn administrator(state: &AuthState, headers: &HeaderMap) -> Result<[u8; 32], StatusCode> {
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
    Ok(digest)
}

fn store(state: &AuthState) -> PandaAdminTest {
    PandaAdminTest::new(PgPandaAdminTest::new(state.accounts.pool().clone()))
}

fn status(error: InboxError) -> StatusCode {
    match error {
        InboxError::Invalid => StatusCode::BAD_REQUEST,
        InboxError::Unauthorized => StatusCode::FORBIDDEN,
        InboxError::Conflict => StatusCode::CONFLICT,
        InboxError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
    }
}

fn last_status(value: Option<&str>) -> &'static str {
    match value {
        None => "Тестовых заданий ещё нет",
        Some("pending" | "leased") => "Ожидает отправки",
        Some("deferred") => "Отложено по ограничению Telegram",
        Some("handoff") => "Передано на отправку, подтверждения пока нет",
        Some("sent") => "Telegram подтвердил приём сообщения",
        Some("unknown" | "awaiting_reconciliation") => "Результат не определён",
        Some("blocked") => "Контакт заблокирован",
        Some("moved") => "Адрес изменился; требуется проверка",
        Some("cancelled") => "Задание отменено",
        Some("expired") => "Срок действия истёк, ожидает обработки",
        Some("rejected" | "dead") => "Сообщение не отправлено",
        _ => "Состояние недоступно",
    }
}

fn body(view: Option<&View>, csrf: &str) -> String {
    let mut html = String::from(
        r#"<section class="section"><div class="container">
<h1>Тестовая доставка Panda Admin</h1>
<p>Изолированное тестовое окружение. Рабочие боты здесь не включаются.</p>"#,
    );
    if let Some(view) = view {
        let paused = if view.paused {
            "Приостановлено"
        } else {
            "Разрешено"
        };
        let mode = match view.mode {
            Mode::Off => "Выключено",
            Mode::Immediate => "Немедленно",
            Mode::Digest => "Дайджест (не поддерживается в тесте)",
        };
        let contact = if view.ready {
            "Готов"
        } else {
            "Недоступен"
        };
        html.push_str(&format!(
            r#"<dl><dt>Тестовый контакт</dt><dd>{contact}</dd>
<dt>Канал</dt><dd>{paused}</dd><dt>Категория</dt><dd>{mode}</dd>
<dt>Последнее задание</dt><dd data-testid="panda-test-status">{}</dd></dl>
<p>Текст тестового сообщения: {}</p>
<form class="admin-form ui-form-panel" method="post" action="{PAGE}">
<input type="hidden" name="csrf_token" value="{}">
<input type="hidden" name="binding" value="{}">
<input type="hidden" name="channel" value="{}">
<input type="hidden" name="category" value="{}">
<input type="hidden" name="request" value="{}">"#,
            last_status(view.latest.as_deref()),
            pages::escape_html(TEST_TEXT),
            pages::escape_html(csrf),
            view.revisions.binding,
            view.revisions.channel,
            view.revisions.category,
            pages::escape_html(&view.request),
        ));
        if view.ready && (view.paused || view.mode != Mode::Immediate) {
            html.push_str(r#"<button class="ui-button" name="action" value="enable" type="submit">Разрешить тестовые уведомления</button>"#);
        }
        if !view.paused && view.mode != Mode::Digest {
            html.push_str(r#"<button class="ui-button" name="action" value="pause" type="submit">Приостановить</button>"#);
        }
        if view.mode != Mode::Off || !view.paused {
            html.push_str(r#"<button class="ui-button" name="action" value="revoke" type="submit">Отозвать согласие</button>"#);
        }
        if view.ready && !view.paused && view.mode == Mode::Immediate {
            html.push_str(r#"<button class="ui-button" name="action" value="enqueue" type="submit">Поставить тестовое сообщение в очередь</button>"#);
        }
        html.push_str("</form><p>Постановка в очередь не означает доставку. Повторный запуск выполняется только отдельным тестовым процессом.</p>");
    } else {
        html.push_str("<p>Нет подтверждённой привязки для настроенного тестового получателя.</p>");
        html.push_str(&link::start_form(csrf));
    }
    html.push_str("</div></section>");
    html
}

async fn page(State(state): State<AuthState>, headers: HeaderMap) -> Response {
    let digest = match administrator(&state, &headers).await {
        Ok(digest) => digest,
        Err(code) => return deny(code),
    };
    let Some(target) = configured_target() else {
        return deny(StatusCode::NOT_FOUND);
    };
    let view =
        match tokio::time::timeout(Duration::from_secs(4), store(&state).view(&digest, target))
            .await
        {
            Ok(Ok(view)) => view,
            Ok(Err(error)) => return deny(status(error)),
            Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
        };
    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
    let html = pages::admin_shell::render(PAGE, &body(view.as_ref(), &csrf));
    let mut response = private_response(
        pages::layout("Тестовая доставка Panda Admin", "Telegram", &html),
        &cookies,
    );
    response.headers_mut().insert(
        "x-robots-tag",
        HeaderValue::from_static("noindex, nofollow"),
    );
    response
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SettingsForm {
    csrf_token: String,
    binding: Option<i64>,
    channel: Option<i64>,
    category: Option<i64>,
    request: Option<String>,
    challenge: Option<String>,
    password: Option<String>,
    candidate: Option<i64>,
    action: String,
}

async fn submit(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Form(form): Form<SettingsForm>,
) -> Response {
    let digest = match administrator(&state, &headers).await {
        Ok(digest) => digest,
        Err(code) => return deny(code),
    };
    if !state.cookies.same_origin(&headers) || !state.cookies.valid_csrf(&headers, &form.csrf_token)
    {
        return deny(StatusCode::FORBIDDEN);
    }
    let Some(target) = configured_target() else {
        return deny(StatusCode::NOT_FOUND);
    };
    if form.action.starts_with("link_") {
        return link::submit_link(&state, &digest, target, form).await;
    }
    let (Some(binding), Some(channel), Some(category), Some(request)) =
        (form.binding, form.channel, form.category, form.request)
    else {
        return deny(StatusCode::BAD_REQUEST);
    };
    if form.challenge.is_some() || form.password.is_some() || form.candidate.is_some() {
        return deny(StatusCode::BAD_REQUEST);
    }
    let action = match form.action.as_str() {
        "enable" => Action::Enable,
        "pause" => Action::Pause,
        "revoke" => Action::Revoke,
        "enqueue" => Action::Enqueue(&request),
        _ => return deny(StatusCode::BAD_REQUEST),
    };
    let expected = Revisions {
        binding,
        channel,
        category,
    };
    match tokio::time::timeout(
        Duration::from_secs(5),
        store(&state).change(&digest, target, expected, action),
    )
    .await
    {
        Ok(Ok(())) => private_response(Redirect::to(PAGE), &[]),
        Ok(Err(error)) => deny(status(error)),
        Err(_) => deny(StatusCode::SERVICE_UNAVAILABLE),
    }
}
