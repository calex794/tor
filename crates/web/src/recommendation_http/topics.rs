//! HOME-05B1 profile form. Session, origin, CSRF and CAS are mandatory.
use super::{api, Runtime};
use crate::{
    auth_cookies::{deny, private_response},
    pages::escape_html,
};
use axum::{
    extract::{Form, State},
    http::HeaderMap,
    response::{Redirect, Response},
};
use serde::Deserialize;
use std::fmt::Write as _;
use tor_recommendations::domain::topic_preferences::TopicPreferences;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TopicsForm {
    expected_revision: i64,
    csrf_token: String,
    preferred_genres: String,
    preferred_tags: String,
    preferred_fandoms: String,
    excluded_genres: String,
    excluded_tags: String,
    excluded_fandoms: String,
}

pub(super) fn form(settings: &TopicPreferences, csrf: &str) -> String {
    let mut html = format!(
        r#"<section class="book-section-card"><h2>Настройки рекомендаций</h2><p>Укажите точные названия из каталога, каждое с новой строки. До 16 значений в каждой группе. Исключения действуют в верхней витрине и рекомендациях, включая продвижение; прямой доступ к книгам не изменяется.</p><form class="auth-form" method="post" action="/me/recommendations/topics"><input type="hidden" name="expected_revision" value="{}"><input type="hidden" name="csrf_token" value="{}">"#,
        settings.revision,
        escape_html(csrf),
    );
    for (name, label, values) in [
        (
            "preferred_genres",
            "Любимые жанры",
            &settings.preferred_genres,
        ),
        (
            "preferred_tags",
            "Любимые теги",
            &settings.preferred_tags,
        ),
        (
            "preferred_fandoms",
            "Любимые фэндомы",
            &settings.preferred_fandoms,
        ),
        (
            "excluded_genres",
            "Исключённые жанры",
            &settings.excluded_genres,
        ),
        (
            "excluded_tags",
            "Исключённые теги",
            &settings.excluded_tags,
        ),
        (
            "excluded_fandoms",
            "Исключённые фэндомы",
            &settings.excluded_fandoms,
        ),
    ] {
        let _ = write!(
            html,
            r#"<label for="rec-{name}">{label}</label><textarea class="ui-input" id="rec-{name}" name="{name}" rows="3">{}</textarea>"#,
            escape_html(&values.join("\n")),
        );
    }
    html.push_str(r#"<button class="ui-button" type="submit">Сохранить предпочтения</button></form></section>"#);
    html
}

pub(super) async fn submit(
    State(state): State<Runtime>,
    headers: HeaderMap,
    Form(form): Form<TopicsForm>,
) -> Response {
    if let Err(status) = api::csrf(&state, &headers, &form.csrf_token) {
        return deny(status);
    }
    let (actor, digest) = match api::actor(&state, &headers).await {
        Ok(value) => value,
        Err(status) => return deny(status),
    };
    let lines = |value: &str| value.lines().map(str::to_owned).collect();
    let preferences = TopicPreferences {
        revision: form.expected_revision,
        preferred_genres: lines(&form.preferred_genres),
        preferred_tags: lines(&form.preferred_tags),
        preferred_fandoms: lines(&form.preferred_fandoms),
        excluded_genres: lines(&form.excluded_genres),
        excluded_tags: lines(&form.excluded_tags),
        excluded_fandoms: lines(&form.excluded_fandoms),
    };
    match state.store.save_topic_preferences(actor, &digest, preferences).await {
        Ok(_) => private_response(Redirect::to("/me/recommendations"), &[]),
        Err(error) => api::error(error),
    }
}
