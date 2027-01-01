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
    repositories::postgres::{
        book_delayed_schedule::{DelayedPreviewPolicy, QueueHead, QueuePreview},
        AuthorDelayedTemplate,
    },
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
    return_to_properties: Option<String>,
    preview_mode: Option<String>,
    preview_count: Option<i32>,
    preview_dates: Option<String>,
    queue_chapter_no: Option<i32>,
    queue_target_moscow: Option<String>,
    adopt_legacy_count: Option<i64>,
    adopt_legacy_confirm: Option<String>,
    csrf_token: Option<String>,
}

pub(super) fn router() -> Router<AuthState> {
    Router::new().route(
        "/me/books/{id}/settings/delayed-publication",
        get(page).post(save),
    )
}

pub(super) fn schedule_fields(
    id: i64,
    schedule: &BookDelayedSchedule,
    template: Option<&AuthorDelayedTemplate>,
    csrf: &str,
    embedded: bool,
) -> String {
    let checked = if schedule.enabled { " checked" } else { "" };
    let times = if schedule.publication_times.is_empty() {
        "06:00".to_owned()
    } else {
        schedule.publication_times.join(", ")
    };
    let return_field = if embedded {
        r#"<input type="hidden" name="return_to_properties" value="1">"#
    } else {
        ""
    };
    let copy_form = template.map_or_else(String::new, |template| {
        format!(
            r#"<form class="author-editor__form bp-schedule-template" method="post" action="/me/books/{id}/settings/delayed-publication">
<fieldset class="author-editor__panel"><legend>Личный шаблон</legend>
<p>Интервал: {days} дн. По Москве: {times}.</p>
<p>Копирование заменит интервал и время только у этой книги. Не меняет, включён ли автоматический выпуск. Последующие правки шаблона не меняют книгу.</p>
<input type="hidden" name="expected_revision" value="{revision}">
<input type="hidden" name="template_revision" value="{template_revision}">
<input type="hidden" name="csrf_token" value="{csrf}">{return_field}
<button class="ui-button" type="submit">Скопировать личный шаблон</button>
<a href="/me/settings">Настройки шаблона</a></fieldset></form>"#,
            days = template.interval_days,
            times = pages::escape_html(&template.publication_times.join(", ")),
            revision = schedule.schedule_revision,
            template_revision = template.revision,
            csrf = pages::escape_html(csrf),
        )
    });
    let back_link = if embedded {
        String::new()
    } else {
        format!(
            r#"<a class="ui-button ui-button--ghost" href="/me/books/{id}">Вернуться к книге</a>"#
        )
    };
    format!(
        r#"<form class="author-editor__form" data-bp-schedule method="post" action="/me/books/{id}/settings/delayed-publication">
<fieldset class="author-editor__panel" aria-label="Расписание по Москве">
<label class="bp-switch-row"><span>Отложенная публикация</span><input type="checkbox" name="enabled" value="on"{checked}><span class="bp-switch" aria-hidden="true"></span></label>
<div class="author-editor__fields bp-schedule-fields">
<div class="author-editor__field"><label for="schedule-interval">Каждые (дней)</label>
<input class="ui-input" type="number" id="schedule-interval" name="interval_days" value="{}" min="1" max="3650" step="1" required></div>
<div class="author-editor__field is-wide"><label for="schedule-times">Время выпуска глав по Москве</label>
<textarea class="ui-textarea" id="schedule-times" name="publication_times" rows="3" maxlength="700" required>{}</textarea>
<p>Укажите от 1 до 100 времён ЧЧ:ММ через запятую в порядке возрастания. Например, 06:00, 06:00, 18:00 — две главы утром и одна вечером. Повтор одного времени означает несколько глав.</p></div>
</div></fieldset><div class="author-editor__actions">
<input type="hidden" name="expected_revision" value="{}">
<input type="hidden" name="csrf_token" value="{}">{return_field}
<button class="ui-button" type="submit">Сохранить расписание</button>
<button class="ui-button ui-button--ghost" type="reset">Отменить изменения</button>
{back_link}
</div></form>{copy_form}"#,
        schedule.interval_days,
        pages::escape_html(&times),
        schedule.schedule_revision,
        pages::escape_html(csrf)
    )
}

pub(super) fn preview_fields(id: i64, policy: &DelayedPreviewPolicy, csrf: &str) -> String {
    let mut options = String::new();
    for (mode, label) in [
        ("hidden", "Скрывать"),
        ("next", "Показывать ближайшие N"),
        ("all", "Показывать все"),
    ] {
        let selected = if policy.mode == mode { " selected" } else { "" };
        options.push_str(&format!(
            r#"<option value="{mode}"{selected}>{label}</option>"#
        ));
    }
    let count = policy.count;
    let revision = policy.revision;
    let csrf = pages::escape_html(csrf);
    let checked = if policy.show_dates { " checked" } else { "" };
    format!(
        r#"<form class="author-editor__form bp-schedule-visibility" method="post" action="/me/books/{id}/settings/delayed-publication">
<fieldset class="author-editor__panel"><legend>Видимость отложенных глав</legend>
<div class="author-editor__fields">
<div class="author-editor__field is-wide"><label for="delay-preview-mode">Показывать читателям</label>
<select id="delay-preview-mode" class="ui-input" name="preview_mode">{options}</select></div>
<div class="author-editor__field"><label for="delay-preview-count">Количество ближайших глав (N)</label>
<input id="delay-preview-count" class="ui-input" type="number" name="preview_count" min="1" max="10000" value="{count}" required></div>
<label class="author-editor__field is-wide author-editor__check"><input type="checkbox" name="preview_dates" value="on"{checked}> Показывать расчётное время выпуска по Москве</label>
<p>Показываются только названия сохранённых подготовленных глав очереди, в том числе ранее сохранённых. Архивные, заблокированные и главы со старыми индивидуальными сроками остаются скрытыми. Чтение и покупка до выпуска недоступны; при выключенном расписании даты отсутствуют.</p>
</div></fieldset><div class="author-editor__actions">
<input type="hidden" name="return_to_properties" value="1">
<input type="hidden" name="expected_revision" value="{revision}">
<input type="hidden" name="csrf_token" value="{csrf}">
<button class="ui-button" type="submit">Сохранить видимость</button>
<button class="ui-button ui-button--ghost" type="reset">Отменить изменения</button></div></form>"#
    )
}

pub(super) fn queue_shift_fields(id: i64, preview: &QueuePreview, csrf: &str) -> String {
    if !preview.schedule.enabled || preview.blocked || preview.waiting == 0 {
        return String::new();
    }
    let csrf = pages::escape_html(csrf);
    let revision = preview.schedule.schedule_revision;
    format!(
        r#"<form class="author-editor__form" method="post" action="/me/books/{id}/settings/delayed-publication">
<fieldset class="author-editor__panel"><legend>Перенос срока главы</legend>
<div class="author-editor__fields">
<div class="author-editor__field"><label for="queue-shift-chapter">Номер главы в отложке</label>
<input id="queue-shift-chapter" class="ui-input" type="number" name="queue_chapter_no" min="1" required></div>
<div class="author-editor__field"><label for="queue-shift-time">Новое время, не раньше (МСК)</label>
<input id="queue-shift-time" class="ui-input" type="datetime-local" name="queue_target_moscow" required></div>
<p>Выбирается ближайший свободный слот по расписанию, не раньше предыдущей главы. Остальные ожидающие главы после выбранной сдвигаются. Предыдущие главы не меняются.</p></div></fieldset>
<div class="author-editor__actions"><input type="hidden" name="return_to_properties" value="1">
<input type="hidden" name="expected_revision" value="{revision}">
<input type="hidden" name="csrf_token" value="{csrf}">
<button class="ui-button" type="submit">Перенести срок</button></div></form>"#
    )
}

pub(super) fn legacy_transition_fields(id: i64, preview: &QueuePreview, csrf: &str) -> String {
    let count = preview.legacy_schedules;
    if count == 0 {
        return String::new();
    }
    if preview.schedule.enabled {
        return "<p>Для перехода на единое расписание сначала выключите автоматический выпуск.</p>"
            .to_owned();
    }
    let csrf = pages::escape_html(csrf);
    let revision = preview.schedule.schedule_revision;
    format!(
        r#"<form class="author-editor__form" method="post" action="/me/books/{id}/settings/delayed-publication">
<fieldset class="author-editor__panel"><legend>Переход на единое расписание</legend>
<p>Будут отменены старые индивидуальные сроки ({count}). Главы останутся закрытыми; тексты и редакции не изменятся. После включения автоматического выпуска даты будут рассчитаны по общей очереди. Если старый выпуск уже выполняется, переход будет отклонён.</p>
<label class="author-editor__check"><input type="checkbox" name="adopt_legacy_confirm" value="1" required> Подтверждаю отмену индивидуальных сроков без публикации глав</label></fieldset>
<input type="hidden" name="adopt_legacy_count" value="{count}">
<input type="hidden" name="expected_revision" value="{revision}">
<input type="hidden" name="return_to_properties" value="1">
<input type="hidden" name="csrf_token" value="{csrf}">
<div class="author-editor__actions"><button class="ui-button" type="submit">Перевести в общую очередь</button></div></form>"#
    )
}

pub(super) fn queue_summary(_id: i64, preview: &QueuePreview) -> String {
    let count = preview.waiting;
    let mut html = format!(
        r#"<div class="bp-queue-summary" role="group" aria-label="Очередь выпуска"><p>Ожидают выпуска: <strong data-queue-count>{count}</strong></p>"#
    );
    if !preview.schedule.enabled {
        html.push_str(
            "<p>Автоматический выпуск выключен. Отложенные главы остаются закрытыми.</p>",
        );
    } else if preview.blocked {
        html.push_str("<p>Расчёт сроков приостановлен: в очереди есть ограничения или старые индивидуальные сроки.</p>");
    } else if count == 0 {
        html.push_str("<p>В очереди пока нет глав.</p>");
    } else if let (Some(next), Some(last), Some(days)) = (
        &preview.next_moscow,
        &preview.last_moscow,
        preview.reserve_days,
    ) {
        let next = pages::escape_html(next);
        let last = pages::escape_html(last);
        html.push_str(&format!(
            r#"<div class="bp-queue-forecast">
            <p>Ближайший выпуск<strong>{next} МСК</strong></p>
            <p>Последний в очереди<strong>{last} МСК</strong></p>
            <p>Запас в календарных днях<strong>{days}</strong></p>
            </div><p>Расчёт по сохранённому расписанию при готовности всех глав.</p>"#
        ));
    } else {
        html.push_str("<p>Расчётные даты пока недоступны.</p>");
    }
    if preview.legacy_schedules > 0 {
        html.push_str(&format!(
            r#"<p>Старые индивидуальные сроки: {}. До перехода на общую очередь эти сроки продолжают действовать.</p>"#,
            preview.legacy_schedules
        ));
    }
    html.push_str("</div>");
    html
}

fn render(
    id: i64,
    schedule: &BookDelayedSchedule,
    template: Option<&AuthorDelayedTemplate>,
    csrf: &str,
    stale: bool,
) -> Html<String> {
    let navigation = pages::account_navigation(&format!("/me/books/{id}"), csrf);
    let conflict = if stale {
        r#"<p role="alert">Расписание уже изменилось. Проверьте текущие настройки перед повторным сохранением.</p>"#
    } else {
        ""
    };
    let header = super::super::book_titles::settings_header(
        id,
        "Отложенная публикация",
        "Расписание глав этой книги. Сохранение расписания не публикует книгу и не гарантирует работу фонового обработчика.",
    );
    let fields = schedule_fields(id, schedule, template, csrf, false);
    let content = format!(
        r#"<section class="me-page author-workspace author-editor"><div class="container account-layout">{navigation}
<div class="account-main">{header}{conflict}{fields}</div></div></section>"#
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
    let embedded = match form.return_to_properties.as_deref() {
        None => false,
        Some("1") => true,
        _ => return deny(StatusCode::BAD_REQUEST),
    };
    if form.adopt_legacy_count.is_some() || form.adopt_legacy_confirm.is_some() {
        if form.enabled.is_some()
            || form.interval_days.is_some()
            || form.publication_times.is_some()
            || form.template_revision.is_some()
            || form.preview_mode.is_some()
            || form.preview_count.is_some()
            || form.preview_dates.is_some()
            || form.queue_chapter_no.is_some()
            || form.queue_target_moscow.is_some()
            || form.adopt_legacy_confirm.as_deref() != Some("1")
            || !embedded
        {
            return deny(StatusCode::BAD_REQUEST);
        }
        let Some(count) = form.adopt_legacy_count else {
            return deny(StatusCode::BAD_REQUEST);
        };
        let Some(token) = state.cookies.session_token(&headers) else {
            return deny(StatusCode::UNAUTHORIZED);
        };
        return match state
            .authoring
            .adopt_legacy_delayed_schedules(
                actor,
                &session_token_digest(&token),
                id,
                form.expected_revision,
                count,
            )
            .await
        {
            Ok(()) => private_response(
                Redirect::to(&format!("/me/books/{id}/settings#bp-release")),
                &[],
            ),
            Err(err) => error(err),
        };
    }
    if form.queue_chapter_no.is_some() || form.queue_target_moscow.is_some() {
        if form.enabled.is_some()
            || form.interval_days.is_some()
            || form.publication_times.is_some()
            || form.template_revision.is_some()
            || form.preview_mode.is_some()
            || form.preview_count.is_some()
            || form.preview_dates.is_some()
            || !embedded
        {
            return deny(StatusCode::BAD_REQUEST);
        }
        let (Some(number), Some(target)) = (form.queue_chapter_no, form.queue_target_moscow) else {
            return deny(StatusCode::BAD_REQUEST);
        };
        let Some(token) = state.cookies.session_token(&headers) else {
            return deny(StatusCode::UNAUTHORIZED);
        };
        return match state
            .authoring
            .move_delayed_queue_chapter(
                actor,
                &session_token_digest(&token),
                id,
                number,
                form.expected_revision,
                &target,
            )
            .await
        {
            Ok(()) => private_response(
                Redirect::to(&format!("/me/books/{id}/settings#bp-release")),
                &[],
            ),
            Err(err) => error(err),
        };
    }
    if form.preview_mode.is_some() || form.preview_count.is_some() || form.preview_dates.is_some() {
        if form.enabled.is_some()
            || form.interval_days.is_some()
            || form.publication_times.is_some()
            || form.template_revision.is_some()
            || !embedded
        {
            return deny(StatusCode::BAD_REQUEST);
        }
        let (Some(mode), Some(count)) = (form.preview_mode, form.preview_count) else {
            return deny(StatusCode::BAD_REQUEST);
        };
        let show_dates = match form.preview_dates.as_deref() {
            None => false,
            Some("on") => true,
            _ => return deny(StatusCode::BAD_REQUEST),
        };
        let Some(token) = state.cookies.session_token(&headers) else {
            return deny(StatusCode::UNAUTHORIZED);
        };
        let requested = DelayedPreviewPolicy {
            mode,
            count,
            show_dates,
            revision: form.expected_revision,
        };
        return match state
            .authoring
            .replace_delayed_preview_policy(actor, &session_token_digest(&token), id, &requested)
            .await
        {
            Ok(_) => private_response(
                Redirect::to(&format!("/me/books/{id}/settings#bp-release")),
                &[],
            ),
            Err(err) => error(err),
        };
    }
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
        Ok(_) if embedded => private_response(
            Redirect::to(&format!("/me/books/{id}/settings#bp-release")),
            &[],
        ),
        Ok(_) => private_response(
            Redirect::to(&format!("/me/books/{id}/settings/delayed-publication")),
            &[],
        ),
        Err(AuthorError::Conflict) => render_current(&state, actor, id, &headers, true).await,
        Err(err) => error(err),
    }
}

pub(super) async fn panel(
    state: &AuthState,
    actor: i64,
    id: i64,
    csrf: &str,
    owner: bool,
) -> Result<String, StatusCode> {
    let preview = match state.authoring.book_queue_preview(actor, id).await {
        Ok(preview) => preview,
        Err(AuthorError::Missing | AuthorError::Forbidden) => return Ok(String::new()),
        Err(_) => return Err(StatusCode::SERVICE_UNAVAILABLE),
    };
    let template = if owner {
        state
            .authoring
            .author_delayed_publication_template(actor)
            .await
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
    } else {
        None
    };
    let mut panel = String::from(r#"<div class="bp-schedule-panel">"#);
    panel.push_str(&schedule_fields(
        id,
        &preview.schedule,
        template.as_ref(),
        csrf,
        true,
    ));
    panel.push_str(&queue_summary(id, &preview));
    if owner {
        match state
            .authoring
            .owned_delayed_preview_policy(actor, id)
            .await
        {
            Ok(policy) => panel.push_str(&preview_fields(id, &policy, csrf)),
            Err(AuthorError::Missing | AuthorError::Forbidden) => {}
            Err(_) => return Err(StatusCode::SERVICE_UNAVAILABLE),
        }
    }
    if owner {
        panel.push_str(&legacy_transition_fields(id, &preview, csrf));
        panel.push_str(&queue_shift_fields(id, &preview, csrf));
    }
    panel.push_str("</div>");
    Ok(panel)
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
