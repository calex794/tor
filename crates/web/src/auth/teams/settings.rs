//! TEAM-09: native owner-only cosmetic edits; no ownership mutation.
use super::{session_failure, team_error, TeamState};
use crate::{auth_cookies::private_response, pages::escape_html};
use axum::{
    extract::{Form, Path, State},
    http::{HeaderMap, StatusCode},
    response::{Redirect, Response},
};
use serde::Deserialize;
use tor_accounts::services::security::session_token_digest;
use tor_books::repositories::translation_teams::{PgTranslationTeams, TeamError, TranslationTeam};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SettingsForm {
    action: String,
    csrf_token: String,
    expected: String,
    name: Option<String>,
    description: Option<String>,
    slug: Option<String>,
}

pub(super) async fn save(
    State(s): State<TeamState>,
    Path(team_id): Path<i64>,
    headers: HeaderMap,
    Form(form): Form<SettingsForm>,
) -> Response {
    if !s.cookies.same_origin(&headers) || !s.cookies.valid_csrf(&headers, &form.csrf_token) {
        return private_response(StatusCode::FORBIDDEN, &[]);
    }
    let Some(token) = s.cookies.session_token(&headers) else {
        return session_failure(StatusCode::UNAUTHORIZED);
    };
    let digest = session_token_digest(&token);
    let actor = match s.accounts.active_session_user(&digest).await {
        Ok(Some(id)) => id,
        Ok(None) => return session_failure(StatusCode::UNAUTHORIZED),
        Err(_) => return session_failure(StatusCode::SERVICE_UNAVAILABLE),
    };
    let repo = PgTranslationTeams::new(s.accounts.pool().clone());
    let result = match (form.action.as_str(), form.name, form.description, form.slug) {
        ("metadata", Some(name), Some(description), None) => {
            repo.update_metadata(
                actor,
                &digest,
                team_id,
                &form.expected,
                &name,
                &description.replace("\r\n", "\n"),
            )
            .await
        }
        ("slug", None, None, Some(slug)) => {
            repo.set_slug(actor, &digest, team_id, &form.expected, &slug)
                .await
        }
        _ => return team_error(TeamError::Invalid),
    };
    match result {
        Ok(()) => private_response(
            Redirect::to(&format!("/me/teams/{team_id}#team-settings")),
            &[],
        ),
        Err(error) => team_error(error),
    }
}

pub(super) fn panel(team: &TranslationTeam, slug: &str, csrf: &str) -> String {
    let id = team.id;
    let revision = team.metadata_revision();
    let name = escape_html(&team.name);
    let description = escape_html(&team.description);
    let slug = escape_html(slug);
    let csrf = escape_html(csrf);
    format!(
        r#"<section id="team-settings" class="book-section-card team-settings">
<h2>Настройки команды</h2>
<form method="post" action="/me/teams/{id}/settings" class="author-editor__form">
<input type="hidden" name="action" value="metadata">
<input type="hidden" name="csrf_token" value="{csrf}">
<input type="hidden" name="expected" value="{revision}">
<label>Название команды<input class="ui-input" name="name" maxlength="100" required value="{name}"></label>
<label>Описание команды<textarea class="ui-textarea" name="description" rows="4" maxlength="2000">{description}</textarea></label>
<button class="ui-button" type="submit">Сохранить название и описание</button></form>
<form method="post" action="/me/teams/{id}/settings" class="author-editor__form">
<input type="hidden" name="action" value="slug">
<input type="hidden" name="csrf_token" value="{csrf}">
<input type="hidden" name="expected" value="{slug}">
<label>Адрес команды (slug)<input class="ui-input" name="slug" value="{slug}" maxlength="64" pattern="[a-z0-9]+(-[a-z0-9]+)*" required></label>
<p>Прежний адрес сохранится и будет перенаправлять на новый.</p>
<button class="ui-button ui-button--ghost" type="submit">Изменить адрес</button></form>
<div class="team-storefront__actions"><a class="ui-button ui-button--ghost" href="/teams/{slug}">Обложка и баннер</a>
<a class="ui-button ui-button--ghost" href="/teams/{slug}?tab=members#team-incoming-applications">Приём заявок</a>
<a class="ui-button ui-button--ghost" href="/me/teams/{id}/books">Публичность команды и книг</a></div>
</section>"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cosmetic_fields_escaped_and_no_transfer_action() {
        let team = TranslationTeam {
            id: 8,
            owner_user_id: 1,
            name: "<team>".into(),
            description: "<script>".into(),
        };
        let html = panel(&team, "ink", "csrf");
        assert!(html.contains("&lt;team&gt;"));
        assert!(html.contains("&lt;script&gt;"));
        assert!(html.contains(r#"name="expected" value="ink""#));
        assert!(html.contains("/me/teams/8/settings"));
        assert!(!html.contains("<script>"));
        assert!(!html.contains("owner_user_id"));
    }
}
