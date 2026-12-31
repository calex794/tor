//! TEAM-06: native owner roster controls and self-withdrawal.
use super::{session_failure, team_error, TeamState};
use crate::{auth_cookies::private_response, pages::escape_html};
use axum::{
    extract::{Form, Path, State},
    http::{HeaderMap, StatusCode},
    response::{Redirect, Response},
};
use serde::Deserialize;
use std::fmt::Write;
use tor_accounts::services::security::session_token_digest;
use tor_books::{
    repositories::translation_teams::{PgTranslationTeams, VisibleTeamAddress},
    services::translation_teams::{ManagedTeamMember, TeamError, TeamMembershipService},
};

const PAGE_SIZE: usize = 24;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct RemoveForm {
    pub(super) csrf_token: Option<String>,
    pub(super) roster_after: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LeaveForm {
    csrf_token: String,
    confirm: bool,
}

pub(super) async fn panel(
    state: &TeamState,
    actor: i64,
    digest: &[u8; 32],
    address: &VisibleTeamAddress,
    after: i64,
    csrf: &str,
) -> Result<String, TeamError> {
    if !address.can_manage {
        return Err(TeamError::Missing);
    }
    if !address.is_owner {
        return Ok(leave_control(address.team_id, csrf));
    }
    let rows = TeamMembershipService::new(state.books.clone())
        .managed_roster(actor, digest, address.team_id, after, PAGE_SIZE as i64 + 1)
        .await?;
    Ok(render(address, &rows, after, csrf))
}

fn visibility_form(team: i64, member: Option<i64>, public: bool, after: i64, csrf: &str) -> String {
    let (action, label) = match (member.is_some(), public) {
        (true, true) => ("member_private", "Скрыть"),
        (true, false) => ("member_public", "Показывать"),
        (false, true) => ("members_private", "Скрыть всех"),
        (false, false) => ("members_public", "Показать всех"),
    };
    let field = member.map_or_else(String::new, |id| {
        format!(r#"<input type="hidden" name="member_id" value="{id}">"#)
    });
    let toggle = if member.is_some() {
        format!(
            r#" role="switch" aria-label="Публичная видимость участника" aria-checked="{public}""#
        )
    } else {
        String::new()
    };
    format!(
        r#"<form method="post" action="/me/teams/{team}/publication">
<input type="hidden" name="csrf_token" value="{csrf}">
<input type="hidden" name="action" value="{action}">
<input type="hidden" name="roster_after" value="{after}">{field}
<button class="ui-button ui-button--ghost" type="submit"{toggle}>{label}</button></form>"#
    )
}

fn render(
    address: &VisibleTeamAddress,
    rows: &[ManagedTeamMember],
    after: i64,
    csrf: &str,
) -> String {
    let team = address.team_id;
    let slug = escape_html(&address.canonical_slug);
    let csrf = escape_html(csrf);
    let mut html = format!(
        r#"<section class="team-roster" aria-labelledby="team-roster-title">
<h2 id="team-roster-title">Участники команды</h2>
<p>Список доступен только владельцу. Изменения видимости сохраняются сразу. Массовое действие применяется ко всем участникам, включая владельца и другие страницы.</p>
<div class="team-roster__actions">{}{}</div>
<ul class="team-roster__list">"#,
        visibility_form(team, None, false, after, &csrf),
        visibility_form(team, None, true, after, &csrf)
    );
    for row in rows.iter().take(PAGE_SIZE) {
        let id = row.user_id;
        let role = if row.is_owner {
            "Владелец"
        } else {
            "Участник"
        };
        let visibility = if row.is_public {
            "Виден"
        } else {
            "Скрыт"
        };
        let inactive = if row.is_active {
            ""
        } else {
            " · Аккаунт неактивен"
        };
        write!(
            html,
            r#"<li class="team-roster__row" data-managed-member="{id}"><div class="team-roster__name"><strong>{}</strong><small>{role} · {visibility}{inactive}</small></div><div class="team-roster__actions">{}"#,
            escape_html(&row.display_name),
            visibility_form(team, Some(id), row.is_public, after, &csrf)
        )
        .expect("String");
        if !row.is_owner {
            write!(
                html,
                r#"<details><summary class="ui-button ui-button--ghost">Исключить</summary>
<p>Книги участника будут отвязаны от команды. Права на книги и покупки сохранятся.</p>
<form method="post" action="/me/teams/{team}/members/{id}/remove">
<input type="hidden" name="csrf_token" value="{csrf}">
<input type="hidden" name="roster_after" value="{after}">
<button class="ui-button ui-button--ghost" type="submit">Удалить из команды</button></form></details>"#
            )
            .expect("String");
        }
        html.push_str("</div></li>");
    }
    if rows.is_empty() {
        html.push_str("<li>Нет участников на этой странице.</li>");
    }
    html.push_str("</ul>");
    html.push_str(r#"<nav class="team-storefront__pager" aria-label="Страницы участников">"#);
    if after > 0 {
        write!(
            html,
            r#"<a class="ui-button ui-button--ghost" href="/teams/{slug}?tab=members">К началу</a>"#
        )
        .expect("String");
    }
    if rows.len() > PAGE_SIZE {
        write!(
            html,
            r#"<a class="ui-button ui-button--ghost" href="/teams/{slug}?tab=members&amp;after={}">Дальше</a>"#,
            rows[PAGE_SIZE - 1].user_id
        )
        .expect("String");
    }
    html.push_str("</nav></section>");
    html
}

/// Deliberate native confirmation without depending on JavaScript.
pub(super) fn leave_control(team: i64, csrf: &str) -> String {
    format!(
        r#"<details class="team-roster__leave"><summary class="ui-button ui-button--ghost">Покинуть команду</summary>
<p>Ваши книги будут исключены из этой команды. Владение, права на главы, покупки и доходы сохранятся.</p>
<form method="post" action="/me/teams/{team}/leave">
<input type="hidden" name="csrf_token" value="{}"><input type="hidden" name="confirm" value="true">
<button class="ui-button ui-button--ghost" type="submit">Подтвердить выход</button></form></details>"#,
        escape_html(csrf)
    )
}

pub(super) async fn return_to_roster(
    state: &TeamState,
    actor: i64,
    team: i64,
    after: Option<i64>,
) -> Response {
    let mut destination = format!("/me/teams/{team}");
    if let Some(after) = after
        && let Ok(slug) = PgTranslationTeams::new(state.accounts.pool().clone())
            .current_slug(actor, team)
            .await
    {
        destination = format!("/teams/{slug}?tab=members&after={after}");
    }
    private_response(Redirect::to(&destination), &[])
}

pub(super) async fn leave(
    State(state): State<TeamState>,
    Path(team_id): Path<i64>,
    headers: HeaderMap,
    Form(form): Form<LeaveForm>,
) -> Response {
    if !state.cookies.same_origin(&headers) || !state.cookies.valid_csrf(&headers, &form.csrf_token)
    {
        return private_response(StatusCode::FORBIDDEN, &[]);
    }
    if !form.confirm {
        return team_error(TeamError::Invalid);
    }
    let Some(token) = state.cookies.session_token(&headers) else {
        return session_failure(StatusCode::UNAUTHORIZED);
    };
    let digest = session_token_digest(&token);
    let actor = match state.accounts.active_session_user(&digest).await {
        Ok(Some(id)) => id,
        Ok(None) => return session_failure(StatusCode::UNAUTHORIZED),
        Err(_) => return session_failure(StatusCode::SERVICE_UNAVAILABLE),
    };
    match TeamMembershipService::new(state.books.clone())
        .leave_team(actor, &digest, team_id)
        .await
    {
        Ok(()) => private_response(Redirect::to("/me/teams"), &[]),
        Err(error) => team_error(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn owner_roster_contains_hidden_members_and_never_removes_owner() {
        let address = VisibleTeamAddress {
            team_id: 3,
            canonical_slug: "ink".into(),
            name: "Team".into(),
            description: String::new(),
            published: false,
            can_manage: true,
            is_owner: true,
        };
        let rows = [
            ManagedTeamMember {
                user_id: 7,
                display_name: "Owner".into(),
                is_owner: true,
                is_public: false,
                is_active: true,
            },
            ManagedTeamMember {
                user_id: 8,
                display_name: "<hidden>".into(),
                is_owner: false,
                is_public: true,
                is_active: false,
            },
        ];
        let html = render(&address, &rows, 0, "a&b");
        assert!(html.contains("data-managed-member=\"7\""));
        assert!(html.contains("data-managed-member=\"8\""));
        assert!(html.contains("&lt;hidden&gt;"));
        assert!(html.contains("a&amp;b"));
        assert!(html.contains("aria-checked=\"false\""));
        assert!(html.contains("aria-checked=\"true\""));
        assert!(html.contains("Аккаунт неактивен"));
        assert!(html.contains("/me/teams/3/members/8/remove"));
        assert!(!html.contains("/me/teams/3/members/7/remove"));
        assert!(!html.contains("/me/teams/3/leave"));
    }
}
