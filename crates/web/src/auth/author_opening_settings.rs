//! ENOT #1467: native draft configuration forms. No execution or rollout.
use super::{deny, session_user, AuthState, NewBookForm};
use crate::{auth_cookies::private_response, pages};
use axum::{
    extract::{Form, Path, State},
    http::{HeaderMap, StatusCode},
    response::{Redirect, Response},
    routing::post,
    Router,
};
use serde::Deserialize;
use tor_accounts::services::security::session_token_digest;
use tor_books::{
    repositories::postgres::{PaidOpeningBookForm, PaidOpeningCadence, PaidOpeningWrite},
    services::{authoring::AuthorError, book_delayed_schedule::parse_publication_times},
};

pub(super) const DEFAULT: PaidOpeningCadence = PaidOpeningCadence {
    enabled: false,
    chapters_per_slot: 1,
    interval_days: 1,
    moscow_minute: 360,
    configured_cap: 0,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OpeningForm {
    expected_revision: i64,
    expected_ownership: Option<i64>,
    mode: Option<String>,
    enabled: Option<String>,
    chapters_per_slot: i32,
    interval_days: i32,
    moscow_time: String,
    configured_cap: i32,
    csrf_token: Option<String>,
}

impl OpeningForm {
    fn cadence(&self) -> Result<PaidOpeningCadence, AuthorError> {
        let enabled = match self.enabled.as_deref() {
            None => false,
            Some("on") => true,
            _ => return Err(AuthorError::Invalid),
        };
        if self.moscow_time.len() != 5
            || self.chapters_per_slot <= 0
            || self.interval_days <= 0
            || self.configured_cap < -1
        {
            return Err(AuthorError::Invalid);
        }
        let minutes = parse_publication_times(std::slice::from_ref(&self.moscow_time))?;
        Ok(PaidOpeningCadence {
            enabled,
            chapters_per_slot: self.chapters_per_slot,
            interval_days: self.interval_days,
            moscow_minute: minutes[0],
            configured_cap: self.configured_cap,
        })
    }

    fn selection(&self) -> Result<PaidOpeningWrite, AuthorError> {
        let cadence = self.cadence()?;
        match self.mode.as_deref() {
            Some("off") => Ok(PaidOpeningWrite::Off),
            Some("inherit") => Ok(PaidOpeningWrite::Inherit),
            Some("override") => Ok(PaidOpeningWrite::Override(cadence)),
            _ => Err(AuthorError::Invalid),
        }
    }
}

/// Omitted fields from an older client mean Off. A new complete form
/// uses the same validation as the existing-book settings.
pub(super) fn reviewed_selection(
    mode: &str,
    enabled: Option<&str>,
    count: i32,
    days: i32,
    time: &str,
    cap: i32,
) -> Result<PaidOpeningWrite, AuthorError> {
    let selection = OpeningForm {
        expected_revision: 0,
        expected_ownership: None,
        mode: Some(mode.to_owned()),
        enabled: enabled.map(str::to_owned),
        chapters_per_slot: count,
        interval_days: days,
        moscow_time: time.to_owned(),
        configured_cap: cap,
        csrf_token: None,
    }
    .selection()?;
    selection.validate()?;
    Ok(selection)
}

/// Omitted fields from an older client mean Off.
pub(super) fn creation_selection(form: &NewBookForm) -> Result<PaidOpeningWrite, AuthorError> {
    if form.opening_mode.is_none()
        && form.opening_enabled.is_none()
        && form.opening_count.is_none()
        && form.opening_days.is_none()
        && form.opening_time.is_none()
        && form.opening_cap.is_none()
    {
        return Ok(PaidOpeningWrite::Off);
    }
    let input = OpeningForm {
        expected_revision: 0,
        expected_ownership: None,
        mode: form.opening_mode.clone(),
        enabled: form.opening_enabled.clone(),
        chapters_per_slot: form.opening_count.ok_or(AuthorError::Invalid)?,
        interval_days: form.opening_days.ok_or(AuthorError::Invalid)?,
        moscow_time: form.opening_time.clone().ok_or(AuthorError::Invalid)?,
        configured_cap: form.opening_cap.ok_or(AuthorError::Invalid)?,
        csrf_token: None,
    };
    input.selection()
}

pub(super) fn template_summary(saved: Option<(i64, PaidOpeningCadence)>) -> String {
    saved.map_or_else(
        || "Шаблон автора ещё не задан. Открытия выключены.".to_owned(),
        |(_, value)| {
            let enabled = if value.enabled && value.configured_cap != 0 {
                "разрешено настройкой"
            } else {
                "выключено настройкой"
            };
            format!(
                "Шаблон: {enabled}; глав за запуск: {}; интервал: {} дн.; время: {:02}:{:02}; исходный лимит: {}.",
                value.chapters_per_slot,
                value.interval_days,
                value.moscow_minute / 60,
                value.moscow_minute % 60,
                value.configured_cap
            )
        },
    )
}

pub(super) fn router() -> Router<AuthState> {
    Router::new()
        .route("/me/settings/paid-opening", post(save_account))
        .route("/me/books/{id}/settings/paid-opening", post(save_book))
}

fn error(err: AuthorError) -> Response {
    match err {
        AuthorError::Missing => deny(StatusCode::NOT_FOUND),
        AuthorError::Forbidden => deny(StatusCode::FORBIDDEN),
        AuthorError::Invalid => deny(StatusCode::BAD_REQUEST),
        AuthorError::Conflict => deny(StatusCode::CONFLICT),
        AuthorError::Unavailable => deny(StatusCode::SERVICE_UNAVAILABLE),
    }
}

pub(super) fn cadence_fields(prefix: &str, value: PaidOpeningCadence) -> String {
    let checked = if value.enabled { " checked" } else { "" };
    let time = format!(
        "{:02}:{:02}",
        value.moscow_minute / 60,
        value.moscow_minute % 60
    );
    format!(
        r#"<label><input type="checkbox" name="enabled" value="on"{checked}> Разрешить автооткрытие по этой настройке</label>
<label for="{prefix}-opening-count">Глав за один запуск</label>
<input id="{prefix}-opening-count" class="ui-input" name="chapters_per_slot" type="number" min="1" value="{count}" required>
<label for="{prefix}-opening-days">Интервал в днях</label>
<input id="{prefix}-opening-days" class="ui-input" name="interval_days" type="number" min="1" value="{days}" required>
<label for="{prefix}-opening-time">Время по Москве</label>
<input id="{prefix}-opening-time" class="ui-input" name="moscow_time" type="time" step="60" value="{time}" required>
<label for="{prefix}-opening-cap">Общий лимит открытий</label>
<input id="{prefix}-opening-cap" class="ui-input" name="configured_cap" type="number" min="-1" value="{cap}" required>
<p>−1 — без ограничения, 0 — выключено. Положительный лимит уменьшается только при успешном открытии. Сохранение не пополняет уже израсходованный остаток.</p>"#,
        count = value.chapters_per_slot,
        days = value.interval_days,
        cap = value.configured_cap,
    )
}

const NOTE: &str = "Сохранение меняет настройки, но не запускает обработчик, не публикует главы и не меняет прежние покупки.";

pub(super) fn account_form(saved: Option<(i64, PaidOpeningCadence)>, csrf: &str) -> String {
    let (revision, value) = saved.unwrap_or((0, DEFAULT));
    format!(
        r#"<section class="book-section-card" id="author-paid-opening"><h2>Автооткрытие платных глав — шаблон автора</h2>
<p>{NOTE} Книги используют шаблон только при явно выбранном наследовании.</p>
<form class="auth-form" method="post" action="/me/settings/paid-opening" data-settings-save-form>
<input type="hidden" name="csrf_token" value="{csrf}">
<input type="hidden" name="expected_revision" value="{revision}">
{fields}<button class="ui-button" type="submit">Сохранить шаблон автооткрытия</button>
</form></section>"#,
        csrf = pages::escape_html(csrf),
        fields = cadence_fields("account", value),
    )
}

pub(super) fn book_form(id: i64, view: PaidOpeningBookForm, csrf: &str) -> String {
    let (mode, custom) = match view.selection {
        PaidOpeningWrite::Off => ("off", DEFAULT),
        PaidOpeningWrite::Inherit => ("inherit", view.inherited.unwrap_or(DEFAULT)),
        PaidOpeningWrite::Override(value) => ("override", value),
    };
    let options = [
        ("off", "Выключено"),
        ("inherit", "Наследовать шаблон автора"),
        ("override", "Собственное расписание книги"),
    ]
    .iter()
    .map(|(key, name)| {
        let selected = if *key == mode { " selected" } else { "" };
        format!(r#"<option value="{key}"{selected}>{name}</option>"#)
    })
    .collect::<Vec<_>>()
    .join("");
    let inherited = if mode == "inherit" {
        view.inherited.map_or_else(
            || "Шаблон автора ещё не задан. Открытия выключены.".to_owned(),
            |value| {
                let enabled = if value.enabled && value.configured_cap != 0 {
                    "разрешено настройкой"
                } else {
                    "выключено настройкой"
                };
                format!(
                    "По шаблону автора: {enabled}; глав за запуск: {}; интервал: {} дн.; исходный лимит: {}.",
                    value.chapters_per_slot, value.interval_days, value.configured_cap
                )
            },
        )
    } else {
        String::new()
    };
    format!(
        r#"<section class="book-section-card" id="book-paid-opening"><h2>Автооткрытие платных глав</h2>
<p>{NOTE}</p>
<form class="auth-form" method="post" action="/me/books/{id}/settings/paid-opening">
<input type="hidden" name="csrf_token" value="{csrf}">
<input type="hidden" name="expected_revision" value="{revision}">
<input type="hidden" name="expected_ownership" value="{ownership}">
<label for="book-opening-mode">Режим автооткрытия</label>
<select id="book-opening-mode" class="ui-input" name="mode">{options}</select>
<p>{inherited} <a href="/me/settings#author-paid-opening">Шаблон автора</a>.</p>
<p>Поля ниже применяются только в режиме собственного расписания.</p>
{fields}<button class="ui-button" type="submit">Сохранить автооткрытие книги</button></form></section>"#,
        csrf = pages::escape_html(csrf),
        revision = view.revision,
        ownership = view.ownership_revision,
        fields = cadence_fields("book", custom),
    )
}

async fn save_account(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Form(form): Form<OpeningForm>,
) -> Response {
    if !state.cookies.same_origin(&headers)
        || !state
            .cookies
            .valid_csrf(&headers, form.csrf_token.as_deref().unwrap_or(""))
    {
        return deny(StatusCode::FORBIDDEN);
    }
    match session_user(&state, &headers).await {
        Ok(Some(_)) => {}
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(status) => return deny(status),
    }
    let Some(token) = state.cookies.session_token(&headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    let digest = session_token_digest(&token);
    if form.mode.is_some() || form.expected_ownership.is_some() {
        return deny(StatusCode::BAD_REQUEST);
    }
    let cadence = match form.cadence() {
        Ok(value) => value,
        Err(err) => return error(err),
    };
    match state
        .authoring
        .save_paid_opening_account_default(&digest, form.expected_revision, cadence)
        .await
    {
        Ok(_) => private_response(Redirect::to("/me/settings#author-paid-opening"), &[]),
        Err(err) => error(err),
    }
}

async fn save_book(
    State(state): State<AuthState>,
    Path(id): Path<i64>,
    headers: HeaderMap,
    Form(form): Form<OpeningForm>,
) -> Response {
    if !state.cookies.same_origin(&headers)
        || !state
            .cookies
            .valid_csrf(&headers, form.csrf_token.as_deref().unwrap_or(""))
    {
        return deny(StatusCode::FORBIDDEN);
    }
    match session_user(&state, &headers).await {
        Ok(Some(_)) => {}
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(status) => return deny(status),
    }
    let Some(token) = state.cookies.session_token(&headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    let digest = session_token_digest(&token);
    let Some(ownership) = form.expected_ownership else {
        return deny(StatusCode::BAD_REQUEST);
    };
    let selection = match form.selection() {
        Ok(value) => value,
        Err(err) => return error(err),
    };
    match state
        .authoring
        .save_paid_opening_book_settings(
            &digest,
            id,
            (ownership, form.expected_revision),
            selection,
        )
        .await
    {
        Ok(_) => private_response(
            Redirect::to(&format!("/me/books/{id}/settings#book-paid-opening")),
            &[],
        ),
        Err(err) => error(err),
    }
}
