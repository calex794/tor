//! Account-owned cadence only; a Book must explicitly copy this template.
use super::{deny, error, pages, private_response, session_user, AuthState};
use axum::{
    extract::{Form, State},
    http::{HeaderMap, StatusCode},
    response::{Redirect, Response},
};
use serde::Deserialize;
use tor_accounts::services::security::session_token_digest;
use tor_books::{repositories::postgres::AuthorDelayedTemplate, services::authoring::AuthorError};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::auth) struct TemplateForm {
    expected_revision: i64,
    interval_days: i32,
    publication_times: String,
    csrf_token: Option<String>,
}

pub(in crate::auth) fn account_form(
    template: Option<&AuthorDelayedTemplate>,
    csrf: &str,
) -> String {
    let (revision, days, times) = template.map_or_else(
        || (0, 1, "06:00".to_owned()),
        |saved| {
            (
                saved.revision,
                saved.interval_days,
                saved.publication_times.join(", "),
            )
        },
    );
    format!(
        r#"<section class="book-section-card"><h2>Шаблон отложенной публикации</h2>
<p>Шаблон не запускает публикацию и не меняет расписание существующих книг.</p>
<form class="auth-form" method="post" action="/me/settings/delayed-publication" data-settings-save-form>
<input type="hidden" name="csrf_token" value="{csrf}">
<input type="hidden" name="expected_revision" value="{revision}">
<label for="author-schedule-days">Интервал в днях</label>
<input class="ui-input" id="author-schedule-days" name="interval_days" type="number" min="1" max="3650" value="{days}" required>
<label for="author-schedule-times">Время по Москве</label>
<textarea class="ui-textarea" id="author-schedule-times" name="publication_times" rows="3" maxlength="700" required>{times}</textarea>
<p>До 100 значений ЧЧ:ММ через запятую, в порядке возрастания. Повторы означают несколько глав.</p>
<button class="ui-button" type="submit">Сохранить шаблон</button></form></section>"#,
        csrf = pages::escape_html(csrf),
        times = pages::escape_html(&times),
    )
}

pub(super) async fn save(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Form(form): Form<TemplateForm>,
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
    let Some(token) = state.cookies.session_token(&headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    if form.publication_times.len() > 700 || !(1..=3650).contains(&form.interval_days) {
        return deny(StatusCode::BAD_REQUEST);
    }
    let times: Vec<String> = form
        .publication_times
        .split(',')
        .map(|value| value.trim().to_owned())
        .collect();
    match state
        .authoring
        .update_author_delayed_publication_template(
            actor,
            &session_token_digest(&token),
            form.expected_revision,
            form.interval_days,
            &times,
        )
        .await
    {
        Ok(_) => private_response(Redirect::to("/me/settings"), &[]),
        Err(AuthorError::Conflict) => private_response(
            (
                StatusCode::CONFLICT,
                pages::private_account_layout(
                    "Шаблон изменился",
                    "Откройте настройки снова, чтобы не потерять более свежие изменения.",
                    r#"<section class="container"><h1>Шаблон уже изменился</h1><p><a href="/me/settings">Открыть текущие настройки</a></p></section>"#,
                ),
            ),
            &[],
        ),
        Err(err) => error(err),
    }
}
