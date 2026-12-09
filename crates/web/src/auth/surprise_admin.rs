//! F-SURPRISE administrative forms; independently audited in F PostgreSQL.
use super::AuthState;
use crate::{
    auth_cookies::{deny, private_response},
    pages,
};
use axum::{
    extract::{Form, Path, State},
    http::{HeaderMap, StatusCode},
    response::{Redirect, Response},
    routing::{get, post},
    Router,
};
use serde::Deserialize;
use std::fmt::Write;
use tor_accounts::services::security::session_token_digest;
use tor_recommendations::repositories::surprises::{
    admin::{AdminSurprise, ExperimentSummary, NewSurprise},
    PgSurprises, SurpriseError,
};

pub(super) fn router() -> Router<AuthState> {
    Router::new()
        .route("/odmen/surprises", get(page))
        .route("/odmen/surprises/policy", post(policy))
        .route("/odmen/surprises/create", post(create))
        .route("/odmen/surprises/{id}/state", post(set_state))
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

fn problem(error: SurpriseError) -> Response {
    deny(match error {
        SurpriseError::Forbidden => StatusCode::FORBIDDEN,
        SurpriseError::Invalid => StatusCode::BAD_REQUEST,
        SurpriseError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PolicyForm {
    csrf_token: String,
    enabled: Option<String>,
    probability_per_mille: i16,
    experiment_enabled: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NewForm {
    csrf_token: String,
    kind: String,
    title: String,
    body: String,
    book_id: String,
    editorial: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct StateForm {
    csrf_token: String,
    state: String,
}

async fn page(State(state): State<AuthState>, headers: HeaderMap) -> Response {
    let digest = match administrator(&state, &headers).await {
        Ok(digest) => digest,
        Err(status) => return deny(status),
    };
    let repo = PgSurprises::new(state.accounts.pool().clone());
    let (enabled, probability, experiment_enabled, items) = match repo.admin_overview(&digest).await
    {
        Ok(value) => value,
        Err(error) => return problem(error),
    };
    let summary = match repo.admin_experiment_summary(&digest).await {
        Ok(value) => value,
        Err(error) => return problem(error),
    };
    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
    let body = render_page(
        enabled,
        probability,
        experiment_enabled,
        &items,
        &summary,
        &csrf,
        super::surprise_http::enabled(),
    );
    private_response(
        pages::layout(
            "Случайные открытия",
            "Редакционная панель сюрпризов",
            &pages::admin_shell::render("/odmen/surprises", &body),
        ),
        &cookies,
    )
}

fn kind_label(kind: &str) -> &'static str {
    match kind {
        "joke" => "Шутка",
        "fact" => "Факт",
        "quote" => "Цитата",
        "book" => "Книга",
        _ => "Неизвестный тип",
    }
}

fn state_label(state: &str) -> &'static str {
    match state {
        "draft" => "Черновик",
        "approved" => "Допущен к выдаче",
        "paused" => "Приостановлен",
        "archived" => "В архиве",
        _ => "Неизвестное состояние",
    }
}

fn render_page(
    enabled: bool,
    probability: i16,
    experiment_enabled: bool,
    items: &[AdminSurprise],
    summary: &[ExperimentSummary],
    csrf: &str,
    runtime_enabled: bool,
) -> String {
    let csrf = pages::escape_html(csrf);
    let status = match (runtime_enabled, enabled) {
        (false, _) => "Публичная функция недоступна на сервере.",
        (true, false) => "Выбор сюрпризов выключен настройкой.",
        (true, true) => "Выбор сюрпризов разрешён.",
    };
    let percent = if probability % 10 == 0 {
        format!("{}%", probability / 10)
    } else {
        format!("{},{}%", probability / 10, probability % 10)
    };
    let mut body = format!(
        r#"<section class="section"><div class="container promotion-workspace"><header class="ui-page-header"><div><h1 class="ui-page-header__title">Случайные открытия</h1><p>Бесплатные редакционные сюрпризы. Оплаченных показов и бонусных денег нет.</p></div></header><section class="book-section-card" data-testid="surprise-policy-status" data-enabled="{enabled}" data-runtime-enabled="{runtime_enabled}"><h2>Состояние функции</h2><p role="status"><strong>{status}</strong></p><p>Сохранённая базовая вероятность: <strong>{percent}</strong>. Эксперимент: {}.</p><details class="promotion-details"><summary>Служебные сведения</summary><p>Для публичной выдачи требуются серверный флаг TOR_SURPRISE_HTTP_ENABLED и настроенный ключ. Настройка ниже не меняет конфигурацию сервера. Выдача также зависит от допустимости читателя и содержимого.</p></details></section><section class="book-section-card"><h2>Настройки появления</h2><form method="post" class="admin-form promotion-form" action="/odmen/surprises/policy"><input type="hidden" name="csrf_token" value="{csrf}"><label class="promotion-check"><input type="checkbox" name="enabled" value="on" {}> Включить выбор сюрпризов</label><label>Вероятность появления, промилле<input class="ui-input" type="number" min="0" max="1000" name="probability_per_mille" value="{probability}" required></label><p class="promotion-hint">0 — никогда; 350 — 35%; 1000 — 100%. Это базовая вероятность, не число подтверждённых показов.</p><label class="promotion-check"><input type="checkbox" name="experiment_enabled" value="on" {}> Включить эксперимент</label><p class="promotion-hint">20% без подарков, 40% мягкий вариант, 40% обычный. По умолчанию выключен.</p><button class="ui-button ui-button--primary" type="submit">Сохранить настройки</button></form></section><section class="book-section-card"><h2>Новый сюрприз</h2><p>Черновик не участвует в выдаче до отдельного одобрения.</p><form method="post" class="admin-form promotion-form" action="/odmen/surprises/create"><input type="hidden" name="csrf_token" value="{csrf}"><label>Тип<select class="ui-select" name="kind"><option value="joke">Шутка</option><option value="fact">Факт</option><option value="quote">Цитата</option><option value="book">Книга</option></select></label><label>Название<input class="ui-input" name="title" maxlength="120" required></label><label>Текст<textarea class="ui-textarea" name="body" maxlength="600" rows="4" required></textarea></label><label>ID публичной книги<input class="ui-input" name="book_id" type="number" min="1"></label><p class="promotion-hint">Для цитаты и рекомендации книги поле обязательно. Номер указан в адресе карточки: /books/123.</p><label class="promotion-check"><input type="checkbox" name="editorial" value="on"> Редакционное продвижение</label><button class="ui-button ui-button--primary" type="submit">Создать черновик</button></form></section><section class="book-section-card"><h2>Содержимое</h2><p>До 100 последних записей. Одобрение разрешает участие в выдаче, но не гарантирует показ.</p>"#,
        if experiment_enabled {
            "включён"
        } else {
            "выключен"
        },
        if enabled { "checked" } else { "" },
        if experiment_enabled { "checked" } else { "" },
    );
    if items.is_empty() {
        body.push_str(r#"<p data-testid="surprise-empty">Сюрпризов пока нет.</p>"#);
    }
    body.push_str(r#"<div class="promotion-records">"#);
    for item in items {
        let title = pages::escape_html(&item.title);
        let state = state_label(&item.state);
        let kind = kind_label(&item.kind);
        let book = item.book_id.map_or_else(|| "—".into(), |v| v.to_string());
        let _ = write!(
            body,
            r#"<article class="promotion-record" data-surprise-content-id="{}" data-state="{}"><header class="promotion-record-header"><h3>{title}</h3><span class="promotion-state">{state}</span></header><p>{kind} {}</p><details class="promotion-details"><summary>Служебные сведения</summary><p>Номер записи: {}. Номер книги: {book}.</p></details><div class="promotion-actions">"#,
            item.id,
            pages::escape_html(&item.state),
            if item.editorial {
                "· Выбор редакции"
            } else {
                ""
            },
            item.id
        );
        let next = match item.state.as_str() {
            "draft" => &[("approved", "Одобрить")][..],
            "approved" => &[("paused", "Приостановить"), ("archived", "В архив")][..],
            "paused" => &[("archived", "В архив")][..],
            _ => &[][..],
        };
        for (target, label) in next {
            let _ = write!(
                body,
                r#"<form method="post" action="/odmen/surprises/{}/state"><input type="hidden" name="csrf_token" value="{csrf}"><input type="hidden" name="state" value="{target}"><button class="ui-button ui-button--ghost" type="submit">{label}</button></form>"#,
                item.id
            );
        }
        body.push_str("</div>");
        if item.state == "approved" {
            body.push_str("<p class=\"promotion-hint\">После приостановки повторное одобрение этой записи не предусмотрено.</p>");
        }
        body.push_str("</article>");
    }
    body.push_str(r#"</div></section><section class="book-section-card" data-testid="surprise-experiment-summary"><h2>Результаты эксперимента</h2><p>Последние 7 завершённых суток, UTC. Это решения и занятые слоты, а не подтверждённые показы или прирост чтения. Группы менее 20 разных аккаунтов скрыты. Оценка эффекта на чтение пока не готова.</p>"#);
    if summary.is_empty() {
        body.push_str("<p>Недостаточно данных для безопасного агрегированного отчёта.</p>");
    } else {
        body.push_str(r#"<div class="admin-table-scroll" tabindex="0" role="region" aria-label="Итоги эксперимента"><table><thead><tr><th>Группа</th><th>Аккаунты</th><th>Дневные решения</th><th>План</th><th>Занятые слоты</th><th>Открытия</th></tr></thead><tbody>"#);
        for entry in summary {
            let arm = match entry.arm.as_str() {
                "control" => "Без подарков",
                "gentle" => "Мягкий вариант",
                "standard" => "Обычный вариант",
                _ => "Неизвестная группа",
            };
            let _ = write!(
                body,
                "<tr><td>{arm}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                entry.unique_accounts,
                entry.evaluated_days,
                entry.planned,
                entry.reserved_slots,
                entry.opens,
            );
        }
        body.push_str("</tbody></table></div>");
    }
    body.push_str("</section></div></section>");
    body
}

async fn policy(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Form(form): Form<PolicyForm>,
) -> Response {
    if !state.cookies.same_origin(&headers) || !state.cookies.valid_csrf(&headers, &form.csrf_token)
    {
        return deny(StatusCode::FORBIDDEN);
    }
    let digest = match administrator(&state, &headers).await {
        Ok(digest) => digest,
        Err(status) => return deny(status),
    };
    let repo = PgSurprises::new(state.accounts.pool().clone());
    let updated = repo
        .admin_policy(
            &digest,
            form.enabled.as_deref() == Some("on"),
            form.probability_per_mille,
            form.experiment_enabled.as_deref() == Some("on"),
        )
        .await;
    match updated {
        Ok(()) => private_response(Redirect::to("/odmen/surprises"), &[]),
        Err(error) => problem(error),
    }
}

async fn create(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Form(form): Form<NewForm>,
) -> Response {
    if !state.cookies.same_origin(&headers) || !state.cookies.valid_csrf(&headers, &form.csrf_token)
    {
        return deny(StatusCode::FORBIDDEN);
    }
    let digest = match administrator(&state, &headers).await {
        Ok(digest) => digest,
        Err(status) => return deny(status),
    };
    let book_id = if form.book_id.trim().is_empty() {
        None
    } else {
        match form.book_id.trim().parse::<i64>() {
            Ok(id) if id > 0 => Some(id),
            _ => return deny(StatusCode::BAD_REQUEST),
        }
    };
    let repo = PgSurprises::new(state.accounts.pool().clone());
    let input = NewSurprise {
        kind: &form.kind,
        title: &form.title,
        body: &form.body,
        book_id,
        editorial: form.editorial.as_deref() == Some("on"),
    };
    let created = repo.admin_create(&digest, &input).await;
    match created {
        Ok(_) => private_response(Redirect::to("/odmen/surprises"), &[]),
        Err(error) => problem(error),
    }
}

async fn set_state(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Form(form): Form<StateForm>,
) -> Response {
    if !state.cookies.same_origin(&headers) || !state.cookies.valid_csrf(&headers, &form.csrf_token)
    {
        return deny(StatusCode::FORBIDDEN);
    }
    let digest = match administrator(&state, &headers).await {
        Ok(digest) => digest,
        Err(status) => return deny(status),
    };
    let repo = PgSurprises::new(state.accounts.pool().clone());
    let updated = repo.admin_state(&digest, id, &form.state).await;
    match updated {
        Ok(true) => private_response(Redirect::to("/odmen/surprises"), &[]),
        Ok(false) => deny(StatusCode::CONFLICT),
        Err(error) => problem(error),
    }
}
