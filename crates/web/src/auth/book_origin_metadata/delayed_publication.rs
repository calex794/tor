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
use tor_books::services::{authoring::AuthorError, book_delayed_schedule::BookDelayedSchedule};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ScheduleForm {
    enabled: Option<String>,
    interval_days: i32,
    expected_revision: i64,
    publication_times: String,
    csrf_token: Option<String>,
}

pub(super) fn router() -> Router<AuthState> {
    Router::new().route(
        "/me/books/{id}/settings/delayed-publication",
        get(page).post(save),
    )
}

fn render(id: i64, schedule: &BookDelayedSchedule, csrf: &str, stale: bool) -> Html<String> {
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
    let content = format!(
        r#"<section class="me-page author-workspace author-editor"><div class="container account-layout">{navigation}
<div class="account-main"><header class="ui-page-header"><div class="ui-page-header__content">
<h1 class="ui-page-header__title">Отложенная публикация</h1>
<p class="ui-page-header__text">Расписание глав этой книги. Сохранение расписания не публикует книгу и не гарантирует работу фонового обработчика.</p>
</div></header>{conflict}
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
</div></form></div></div></section>"#,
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

async fn page(State(state): State<AuthState>, Path(id): Path<i64>, headers: HeaderMap) -> Response {
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return private_response(Redirect::to("/login"), &[]),
        Err(status) => return deny(status),
    };
    match state.authoring.get_book_delayed_schedule(actor, id).await {
        Ok(schedule) => {
            let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
            private_response(render(id, &schedule, &csrf, false), &cookies)
        }
        Err(err) => error(err),
    }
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
    if form.publication_times.len() > 700 || !(1..=3650).contains(&form.interval_days) {
        return deny(StatusCode::BAD_REQUEST);
    }
    let times: Vec<String> = form
        .publication_times
        .split(',')
        .map(|time| time.trim().to_owned())
        .collect();
    match state
        .authoring
        .replace_book_delayed_schedule_checked(
            actor,
            id,
            enabled,
            form.interval_days,
            &times,
            form.expected_revision,
        )
        .await
    {
        Ok(_) => private_response(
            Redirect::to(&format!("/me/books/{id}/settings/delayed-publication")),
            &[],
        ),
        Err(AuthorError::Conflict) => {
            match state.authoring.get_book_delayed_schedule(actor, id).await {
                Ok(schedule) => {
                    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
                    let mut response = private_response(render(id, &schedule, &csrf, true), &cookies);
                    *response.status_mut() = StatusCode::CONFLICT;
                    response
                }
                Err(err) => error(err),
            }
        }
        Err(err) => error(err),
    }
}
