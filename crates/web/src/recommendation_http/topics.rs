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
    topic_preferences::{TopicPreferences, MAX_EXCLUDED_OWNERS, MAX_TOPIC_BYTES},
};
use tor_search::services::catalog_taxonomy::CatalogTaxonomyView;
use crate::pages::account::settings::SettingsTab;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TopicsForm {
    expected_revision: i64,
    csrf_token: String,
    return_tab: Option<String>,
    preferred_genres: String,
    preferred_tags: String,
    preferred_fandoms: String,
    excluded_genres: String,
    excluded_tags: String,
    excluded_fandoms: String,
    #[serde(default)]
    add_preferred_genres: Option<String>,
    #[serde(default)]
    add_preferred_tags: Option<String>,
    #[serde(default)]
    add_preferred_fandoms: Option<String>,
    #[serde(default)]
    add_excluded_genres: Option<String>,
    #[serde(default)]
    add_excluded_tags: Option<String>,
    #[serde(default)]
    add_excluded_fandoms: Option<String>,
    #[serde(default)]
    excluded_owners: Option<String>,
}

#[cfg(test)]
fn form(
    settings: &TopicPreferences,
    csrf: &str,
    owner_labels: &[(i64, String)],
    taxonomy: &CatalogTaxonomyView,
) -> String {
    render_form(settings, csrf, owner_labels, taxonomy, None)
}

pub(super) fn tab_form(
    settings: &TopicPreferences,
    csrf: &str,
    owner_labels: &[(i64, String)],
    taxonomy: &CatalogTaxonomyView,
    tab: SettingsTab,
) -> String {
    render_form(settings, csrf, owner_labels, taxonomy, Some(tab))
}

fn render_form(
    settings: &TopicPreferences,
    csrf: &str,
    owner_labels: &[(i64, String)],
    taxonomy: &CatalogTaxonomyView,
    tab: Option<SettingsTab>,
) -> String {
    let heading = if tab == Some(SettingsTab::Exclusions) { "Исключённые темы и авторы" } else { "Настройки рекомендаций" };
    let mut html = format!(
        r#"<section class="book-section-card"><h2>{heading}</h2><p>Выберите тему из каталога и сохраните. За одно сохранение можно добавить по одной теме в каждую группу. Уже выбранные и редкие темы можно редактировать по строкам. До 16 значений в каждой группе. Исключения действуют в верхней витрине и рекомендациях, включая продвижение; прямой доступ к книгам не изменяется.</p><form class="auth-form" method="post" action="/me/recommendations/topics" data-settings-save-form><input type="hidden" name="expected_revision" value="{}"><input type="hidden" name="csrf_token" value="{}">"#,
        settings.revision,
        escape_html(csrf),
    );
    if let Some(tab) = tab {
        let _ = write!(html, r#"<input type="hidden" name="return_tab" value="{}">"#, tab.key());
    }
    for (name, label, values, available) in [
        (
            "preferred_genres",
            "Любимые жанры",
            &settings.preferred_genres,
            &taxonomy.genres,
        ),
        (
            "preferred_tags",
            "Любимые теги",
            &settings.preferred_tags,
            &taxonomy.tags,
        ),
        (
            "preferred_fandoms",
            "Любимые фэндомы",
            &settings.preferred_fandoms,
            &taxonomy.fandoms,
        ),
        (
            "excluded_genres",
            "Исключённые жанры",
            &settings.excluded_genres,
            &taxonomy.genres,
        ),
        (
            "excluded_tags",
            "Исключённые теги",
            &settings.excluded_tags,
            &taxonomy.tags,
        ),
        (
            "excluded_fandoms",
            "Исключённые фэндомы",
            &settings.excluded_fandoms,
            &taxonomy.fandoms,
        ),
    ] {
        let preferred = name.starts_with("preferred_");
        let visible = match tab {
            Some(SettingsTab::Recommendations) => preferred,
            Some(SettingsTab::Exclusions) => !preferred,
            _ => true,
        };
        if !visible {
            // Complete-row CAS is preserved; stale forms cannot erase a
            // concurrent update from the other tab.
            let _ = write!(html, r#"<textarea hidden name="{name}">{}</textarea>"#, escape_html(&values.join("\n")));
            continue;
        }
        let _ = write!(
            html,
            r#"<label for="rec-{name}">{label}</label><textarea class="ui-input" id="rec-{name}" name="{name}" rows="3">{}</textarea>"#,
            escape_html(&values.join("\n")),
        );
        catalog_select(&mut html, name, label, values, available);
    }
    if taxonomy.genres.is_empty() && taxonomy.tags.is_empty() && taxonomy.fandoms.is_empty() {
        html.push_str("<p>Список тем каталога пока недоступен. Сохранённые значения можно редактировать вручную.</p>");
    }
    if tab != Some(SettingsTab::Recommendations) {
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
    }
    html.push_str(r#"<button class="ui-button" type="submit">Сохранить предпочтения</button></form></section>"#);
    html
}

// Use the existing exact public-catalogue facet projection. It is maintained
// transactionally by Book; never scan all book metadata for a profile form.
pub(super) async fn catalogue_topics(state: &Runtime) -> CatalogTaxonomyView {
    let search = tor_search::PgSearch::new(state.accounts.pool().clone());
    match tokio::time::timeout(
        std::time::Duration::from_millis(150),
        search.taxonomy_options(),
    )
    .await
    {
        Ok(Ok(value)) => CatalogTaxonomyView::new(value.genres, value.tags, value.fandoms),
        _ => CatalogTaxonomyView::default(),
    }
}

fn catalog_select(
    html: &mut String,
    name: &str,
    label: &str,
    selected: &[String],
    available: &[String],
) {
    if available.is_empty() {
        return;
    }
    let _ = write!(
        html,
        r#"<label for="rec-add-{name}">Добавить: {label}</label><select class="ui-select" id="rec-add-{name}" name="add_{name}"><option value="">Не добавлять</option>"#,
    );
    for value in available.iter().take(100) {
        if value.is_empty()
            || value.len() > MAX_TOPIC_BYTES
            || value.trim() != value
            || value.chars().any(char::is_control)
            || selected.contains(value)
        {
            continue;
        }
        let escaped = escape_html(value);
        let _ = write!(html, r#"<option value="{escaped}">{escaped}</option>"#);
    }
    html.push_str("</select>");
}

fn chosen_topics(existing: &str, addition: Option<String>) -> Vec<String> {
    let mut values: Vec<String> = existing.lines().map(str::to_owned).collect();
    if let Some(value) = addition.filter(|value| !value.is_empty()) {
        values.push(value);
    }
    values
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
    let mut choices = Vec::with_capacity(entries.len());
    let mut handles = Vec::new();
    for entry in entries {
        if let Some(handle) = entry.strip_prefix('@') {
            handles.push(handle);
            choices.push(None);
        } else if let Some(value) = entry.strip_prefix("id:") {
            let id = value.parse::<i64>().map_err(|_| FeedbackError::Invalid)?;
            if !current.excluded_owner_ids.contains(&id) {
                return Err(FeedbackError::Invalid);
            }
            choices.push(Some(id));
        } else {
            return Err(FeedbackError::Invalid);
        }
    }
    let mut resolved = state
        .accounts
        .public_profile_ids_by_handles(&handles)
        .await
        .map_err(|_| FeedbackError::Unavailable)?
        .into_iter();
    // An unresolved new handle rejects the entire submission. Existing
    // numeric IDs are still accepted only from this reader's saved choices.
    choices
        .into_iter()
        .map(|id| {
            id.or_else(|| resolved.next().flatten())
                .ok_or(FeedbackError::Invalid)
        })
        .collect()
}

// Only resolve identities already in the reader's saved preference row.
pub(super) async fn owner_labels(state: &Runtime, ids: &[i64]) -> Vec<(i64, String)> {
    match tokio::time::timeout(
        std::time::Duration::from_millis(150),
        state.accounts.public_profile_labels(ids),
    )
    .await
    {
        Ok(Ok(labels)) => labels,
        _ => Vec::new(),
    }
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
    let destination = match form.return_tab.as_deref() {
        None => "/me/settings?tab=recommendations",
        Some("recommendations") => "/me/settings?tab=recommendations",
        Some("exclusions") => "/me/settings?tab=exclusions",
        _ => return deny(axum::http::StatusCode::BAD_REQUEST),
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
    let preferences = TopicPreferences {
        revision: form.expected_revision,
        preferred_genres: chosen_topics(&form.preferred_genres, form.add_preferred_genres),
        preferred_tags: chosen_topics(&form.preferred_tags, form.add_preferred_tags),
        preferred_fandoms: chosen_topics(&form.preferred_fandoms, form.add_preferred_fandoms),
        excluded_genres: chosen_topics(&form.excluded_genres, form.add_excluded_genres),
        excluded_tags: chosen_topics(&form.excluded_tags, form.add_excluded_tags),
        excluded_fandoms: chosen_topics(&form.excluded_fandoms, form.add_excluded_fandoms),
        excluded_owner_ids,
    };
    match state
        .store
        .save_topic_preferences(actor, &digest, preferences)
        .await
    {
        Ok(_) => private_response(Redirect::to(destination), &[]),
        Err(error) => api::error(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_tabs_preserve_complete_revisioned_form_without_duplicate_controls() {
        let settings = TopicPreferences {
            revision: 5,
            preferred_genres: vec!["Fantasy".into()],
            excluded_tags: vec!["<hidden>".into()],
            ..Default::default()
        };
        let taxonomy = CatalogTaxonomyView::default();
        let preferred = tab_form(&settings, "csrf", &[], &taxonomy, SettingsTab::Recommendations);
        assert!(preferred.contains("name=\"return_tab\" value=\"recommendations\""));
        assert!(preferred.contains("name=\"expected_revision\" value=\"5\""));
        assert!(preferred.contains("id=\"rec-preferred_genres\""));
        assert!(preferred.contains("<textarea hidden name=\"excluded_tags\">&lt;hidden&gt;</textarea>"));
        assert!(!preferred.contains("id=\"rec-excluded-owners\""));
        let excluded = tab_form(&settings, "csrf", &[], &taxonomy, SettingsTab::Exclusions);
        assert!(excluded.contains("<textarea hidden name=\"preferred_genres\">Fantasy</textarea>"));
        assert!(excluded.contains("id=\"rec-excluded_tags\""));
        assert!(excluded.contains("id=\"rec-excluded-owners\""));
        assert!(!excluded.contains("id=\"rec-preferred_genres\""));
    }

    #[test]
    fn catalog_choices_are_escaped_and_preserve_existing_values() {
        let settings = TopicPreferences {
            preferred_tags: vec!["rare old tag".into(), "already selected".into()],
            ..Default::default()
        };
        let taxonomy = CatalogTaxonomyView::new(
            vec!["Fantasy".into()],
            vec![
                "already selected".into(),
                "<script>fixture</script>".into(),
                "x".repeat(MAX_TOPIC_BYTES + 1),
            ],
            vec!["Marvel".into()],
        );
        let html = form(&settings, "csrf", &[], &taxonomy);
        assert!(html.contains("name=\"add_preferred_genres\""));
        assert!(html.contains("name=\"add_excluded_fandoms\""));
        assert!(html.contains("rare old tag"));
        assert!(html.contains("&lt;script&gt;fixture&lt;/script&gt;"));
        assert!(!html.contains("<script>"));
        assert!(!html.contains(&"x".repeat(MAX_TOPIC_BYTES + 1)));
        assert_eq!(
            chosen_topics("rare old tag", Some("new tag".into())),
            vec!["rare old tag", "new tag"]
        );
        assert_eq!(chosen_topics("rare old tag", None), vec!["rare old tag"]);
        let fallback = form(&settings, "csrf", &[], &CatalogTaxonomyView::default());
        assert!(fallback.contains("rare old tag"));
        assert!(!fallback.contains("name=\"add_preferred_tags\""));
    }
}
