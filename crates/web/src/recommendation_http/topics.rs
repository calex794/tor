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
use tor_recommendations::domain::{
    feedback::FeedbackError,
    topic_preferences::{MAX_EXCLUDED_OWNERS, TopicPreferences},
};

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
    #[serde(default)]
    excluded_owners: Option<String>,
}

pub(super) fn form(
    settings: &TopicPreferences,
    csrf: &str,
    owner_labels: &[(i64, String)],
) -> String {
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
        ("preferred_tags", "Любимые теги", &settings.preferred_tags),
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
        ("excluded_tags", "Исключённые теги", &settings.excluded_tags),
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
    let owners = settings
        .excluded_owner_ids
        .iter()
        .map(|id| format!("id:{id}"))
        .collect::<Vec<_>>()
        .join("\n");
    let _ = write!(
        html,
        r#"<label for="rec-excluded-owners">Скрытые авторы</label><p>Добавьте публичный логин с @, по одному на строку. Уже сохранённые id: обозначают конкретные аккаунты, а не изменяемые имена. Чтобы вернуть автора, удалите его строку. До 16 аккаунтов.</p><textarea class="ui-input" id="rec-excluded-owners" name="excluded_owners" rows="3">{}</textarea>"#,
        escape_html(&owners),
    );
    if !owner_labels.is_empty() {
        html.push_str("<ul>");
        for (id, label) in owner_labels {
            let _ = write!(html, "<li>id:{id} — {}</li>", escape_html(label));
        }
        html.push_str("</ul>");
    }
    html.push_str(r#"<button class="ui-button" type="submit">Сохранить предпочтения</button></form></section>"#);
    html
}

// Numeric IDs can only preserve a choice already owned by this reader.
// A new choice resolves a public account handle through A's existing port.
async fn resolve_owners(
    state: &Runtime,
    actor: i64,
    digest: &[u8; 32],
    input: Option<&str>,
) -> Result<Vec<i64>, FeedbackError> {
    let current = state.store.topic_preferences(actor, digest).await?;
    let Some(input) = input else {
        return Ok(current.excluded_owner_ids);
    };
    if input.len() > 4096 {
        return Err(FeedbackError::Limited);
    }
    let entries: Vec<_> = input
        .lines()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .collect();
    if entries.len() > MAX_EXCLUDED_OWNERS {
        return Err(FeedbackError::Limited);
    }
    let mut ids = Vec::with_capacity(entries.len());
    for entry in entries {
        let id = if let Some(handle) = entry.strip_prefix('@') {
            let (id, _, _) = state
                .accounts
                .public_profile_by_handle(handle)
                .await
                .map_err(|_| FeedbackError::Unavailable)?
                .ok_or(FeedbackError::Invalid)?;
            id
        } else if let Some(value) = entry.strip_prefix("id:") {
            let id = value.parse::<i64>().map_err(|_| FeedbackError::Invalid)?;
            if !current.excluded_owner_ids.contains(&id) {
                return Err(FeedbackError::Invalid);
            }
            id
        } else {
            return Err(FeedbackError::Invalid);
        };
        ids.push(id);
    }
    Ok(ids)
}

// Only resolve identities already in the reader's saved preference row.
pub(super) async fn owner_labels(state: &Runtime, ids: &[i64]) -> Vec<(i64, String)> {
    let lookup = async {
        let mut labels = Vec::new();
        for &id in ids {
            if let Ok(Some((name, handle))) = state.accounts.public_profile_address_parts(id).await
                && let Some(label) = handle.map(|value| format!("@{value}")).or(name)
            {
                labels.push((id, label));
            }
        }
        labels
    };
    tokio::time::timeout(std::time::Duration::from_millis(150), lookup)
        .await
        .unwrap_or_default()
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
    let excluded_owner_ids = match tokio::time::timeout(
        std::time::Duration::from_millis(750),
        resolve_owners(&state, actor, &digest, form.excluded_owners.as_deref()),
    )
    .await
    {
        Ok(Ok(value)) => value,
        Ok(Err(error)) => return api::error(error),
        Err(_) => return api::error(FeedbackError::Unavailable),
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
        excluded_owner_ids,
    };
    match state
        .store
        .save_topic_preferences(actor, &digest, preferences)
        .await
    {
        Ok(_) => private_response(Redirect::to("/me/recommendations"), &[]),
        Err(error) => api::error(error),
    }
}
