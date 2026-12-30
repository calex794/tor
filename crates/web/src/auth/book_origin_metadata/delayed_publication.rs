//! S058: edit the same durable book cadence saved during creation.
use super::super::{deny, session_user, AuthState};
use crate::{auth_cookies::private_response, pages};
use axum::{
    extract::{Form, Path, State},
    http::{HeaderMap, StatusCode},
    response::{Html, Redirect, Response},
    routing::get,
    Router,
};
use serde::Deserialize;
use tor_accounts::services::security::session_token_digest;
use tor_books::{
    repositories::postgres::{book_delayed_schedule::QueueHead, AuthorDelayedTemplate},
    services::{authoring::AuthorError, book_delayed_schedule::BookDelayedSchedule},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ScheduleForm {
    enabled: Option<String>,
    interval_days: Option<i32>,
    expected_revision: i64,
    publication_times: Option<String>,
    template_revision: Option<i64>,
    csrf_token: Option<String>,
}

pub(super) fn router() -> Router<AuthState> {
    Router::new().route(
        "/me/books/{id}/settings/delayed-publication",
        get(page).post(save),
    )
}

fn render(
    id: i64,
    schedule: &BookDelayedSchedule,
    template: Option<&AuthorDelayedTemplate>,
    csrf: &str,
    stale: bool,
) -> Html<String> {
    let checked = if schedule.enabled { " checked" } else { "" };
    let times = if schedule.publication_times.is_empty() {
        "06:00".to_owned()
    } else {
        schedule.publication_times.join(", ")
    };
    let navigation = pages::account_navigation(&format!("/me/books/{id}"), csrf);
    let conflict = if stale {
        r#"<p role="alert">Расписание уже изменилось. Проверьте текущие настройки перед повторным сохранением.</p>"#
    } else {
        ""
    };
    let copy_form = template.map_or_else(String::new, |template| {
        format!(
            r#"<form class="author-editor__form" method="post" action="/me/books/{id}/settings/delayed-publication">
<fieldset class="author-editor__panel"><legend>Личный шаблон</legend>
<p>Интервал: {days} дн. По Москве: {times}.</p>
<p>Копирование заменит интервал и время только у этой книги. Не меняет, включена ли отложенная публикация. Последующие правки шаблона не меняют книгу.</p>
<input type="hidden" name="expected_revision" value="{revision}">
<input type="hidden" name="template_revision" value="{template_revision}">
<input type="hidden" name="csrf_token" value="{csrf}">
<button class="ui-button" type="submit">Скопировать личный шаблон</button>
<a href="/me/settings">Настройки шаблона</a></fieldset></form>"#,
            days = template.interval_days,
            times = pages::escape_html(&template.publication_times.join(", ")),
            revision = schedule.schedule_revision,
            template_revision = template.revision,
            csrf = pages::escape_html(csrf),
        )
    });
    let header = super::super::book_titles::settings_header(
        id,
        "Отложенная публикация",
        "Расписание глав этой книги. Сохранение расписания не публикует книгу и не гарантирует работу фонового обработчика.",
    );
    let content = format!(
        r#"<section class="me-page author-workspace author-editor"><div class="container account-layout">{navigation}
<div class="account-main">{header}{conflict}
<form class="author-editor__form" method="post" action="/me/books/{id}/settings/delayed-publication">
<fieldset class="author-editor__panel"><legend>Расписание по Москве</legend>
<div class="author-editor__fields">
<label class="author-editor__field is-wide author-editor__check"><input type="checkbox" name="enabled" value="on"{checked}> Включить отложенную публикацию глав</label>
<div class="author-editor__field"><label for="schedule-interval">Каждые (дней)</label>
<input class="ui-input" type="number" id="schedule-interval" name="interval_days" value="{}" min="1" max="3650" step="1" required></div>
<div class="author-editor__field is-wide"><label for="schedule-times">Время выпуска глав по Москве</label>
<textarea class="ui-textarea" id="schedule-times" name="publication_times" rows="3" maxlength="700" required>{}</textarea>
<p>Укажите от 1 до 100 времён ЧЧ:ММ через запятую в порядке возрастания. Например, 06:00, 06:00, 18:00 — две главы утром и одна вечером. Повтор одного времени означает несколько глав.</p></div>
</div></fieldset><div class="author-editor__actions">
<input type="hidden" name="expected_revision" value="{}">
<input type="hidden" name="csrf_token" value="{}">
<button class="ui-button" type="submit">Сохранить расписание</button>
<a class="ui-button ui-button--ghost" href="/me/books/{id}">Вернуться к книге</a>
</div></form>{copy_form}</div></div></section>"#,
        schedule.interval_days,
        pages::escape_html(&times),
        schedule.schedule_revision,
        pages::escape_html(csrf)
    );
    pages::private_account_layout("Отложенная публикация", "Расписание глав книги.", &content)
}

fn error(error: AuthorError) -> Response {
    match error {
        AuthorError::Invalid => deny(StatusCode::BAD_REQUEST),
        AuthorError::Missing | AuthorError::Forbidden => deny(StatusCode::NOT_FOUND),
        AuthorError::Conflict => deny(StatusCode::CONFLICT),
        AuthorError::Unavailable => deny(StatusCode::SERVICE_UNAVAILABLE),
    }
}

async fn render_current(
    state: &AuthState,
    actor: i64,
    id: i64,
    headers: &HeaderMap,
    stale: bool,
) -> Response {
    let schedule = match state.authoring.get_book_delayed_schedule(actor, id).await {
        Ok(schedule) => schedule,
        Err(err) => return error(err),
    };
    let template = match state.authoring.owned_chapter_price_default(actor, id).await {
        Ok(Some(_)) => match state
            .authoring
            .author_delayed_publication_template(actor)
            .await
        {
            Ok(template) => template,
            Err(err) => return error(err),
        },
        Ok(None) => None,
        Err(err) => return error(err),
    };
    let (csrf, cookies) = state.cookies.csrf_for_page(headers);
    let mut response = private_response(
        render(id, &schedule, template.as_ref(), &csrf, stale),
        &cookies,
    );
    if stale {
        *response.status_mut() = StatusCode::CONFLICT;
    }
    response
}

async fn page(State(state): State<AuthState>, Path(id): Path<i64>, headers: HeaderMap) -> Response {
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return private_response(Redirect::to("/login"), &[]),
        Err(status) => return deny(status),
    };
    render_current(&state, actor, id, &headers, false).await
}

async fn save(
    State(state): State<AuthState>,
    Path(id): Path<i64>,
    headers: HeaderMap,
    Form(form): Form<ScheduleForm>,
) -> Response {
    if !state.cookies.same_origin(&headers)
        || !state
            .cookies
            .valid_csrf(&headers, form.csrf_token.as_deref().unwrap_or(""))
    {
        return deny(StatusCode::FORBIDDEN);
    }
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(status) => return deny(status),
    };
    let enabled = match form.enabled.as_deref() {
        None => false,
        Some("on") => true,
        _ => return deny(StatusCode::BAD_REQUEST),
    };
    let result = match (
        form.template_revision,
        form.interval_days,
        form.publication_times,
    ) {
        (Some(template_revision), None, None) if !enabled => {
            let Some(token) = state.cookies.session_token(&headers) else {
                return deny(StatusCode::UNAUTHORIZED);
            };
            state
                .authoring
                .copy_author_delayed_publication_template(
                    actor,
                    &session_token_digest(&token),
                    id,
                    form.expected_revision,
                    template_revision,
                )
                .await
        }
        (None, Some(days), Some(raw)) if (1..=3650).contains(&days) && raw.len() <= 700 => {
            let times: Vec<String> = raw.split(',').map(|time| time.trim().to_owned()).collect();
            state
                .authoring
                .replace_book_delayed_schedule_checked(
                    actor,
                    id,
                    enabled,
                    days,
                    &times,
                    form.expected_revision,
                )
                .await
        }
        _ => return deny(StatusCode::BAD_REQUEST),
    };
    match result {
        Ok(_) => private_response(
            Redirect::to(&format!("/me/books/{id}/settings/delayed-publication")),
            &[],
        ),
        Err(AuthorError::Conflict) => render_current(&state, actor, id, &headers, true).await,
        Err(err) => error(err),
    }
}

pub(super) async fn queue_form(
    state: &AuthState,
    actor: i64,
    id: i64,
    csrf: &str,
    owner: bool,
) -> Result<String, StatusCode> {
    if !owner {
        return Ok(String::new());
    }
    match state.authoring.owned_queue_head(actor, id).await {
        Ok(Some(first)) => Ok(release_form(id, csrf, &first, state.paid_author_available)),
        Ok(None) => Ok(String::new()),
        Err(_) => Err(StatusCode::SERVICE_UNAVAILABLE),
    }
}

pub(super) fn release_form(id: i64, csrf: &str, first: &QueueHead, allow_paid: bool) -> String {
    let title = pages::escape_html(&first.title);
    let access = if first.paid {
        "Платная глава в очереди"
    } else {
        "Бесплатная глава в очереди"
    };
    let number = first.number;
    let label = format!("<p>{access} · №{number} · {title}</p>");
    let Some(version) = first.version_id else {
        return format!("{label}<p>Выпуск приостановлен. Проверьте готовность главы и ограничения публикации.</p>");
    };
    if first.paid && !allow_paid {
        return format!("{label}<p>Платная публикация временно недоступна.</p>");
    }
    format!(
        r#"<form method="post" action="/me/books/{id}/chapters/{}/release">
{label}
<input type="hidden" name="csrf_token" value="{}">
<input type="hidden" name="expected_revision" value="{}">
<input type="hidden" name="version_id" value="{version}">
<button class="ui-button" type="submit">Выпустить следующую главу</button>
</form>"#,
        first.chapter_id,
        pages::escape_html(csrf),
        first.revision,
    )
}
