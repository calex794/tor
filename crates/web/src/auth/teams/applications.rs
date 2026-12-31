//! TEAM-07B: native recruitment and private request history.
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
    services::translation_teams::{TeamApplication, TeamApplicationService, TeamError},
};

const HISTORY: &str = "/me/teams#team-applications";
const PAGE_SIZE: usize = 49;

#[derive(Default, Deserialize)]
pub(super) struct HistoryQuery {
    pub(super) before: Option<i64>,
    pub(super) invite_before: Option<i64>,
    pub(super) teams_before: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ApplicationForm {
    csrf_token: String,
    action: String,
    application_id: Option<i64>,
}

fn action_form(team: i64, action: &str, id: Option<i64>, label: &str, csrf: &str) -> String {
    let field = id.map_or_else(String::new, |id| {
        format!(r#"<input type="hidden" name="application_id" value="{id}">"#)
    });
    format!(
        r#"<form method="post" action="/me/teams/{team}/applications">
<input type="hidden" name="csrf_token" value="{}"><input type="hidden" name="action" value="{action}">{field}
<button class="ui-button ui-button--ghost" type="submit">{label}</button></form>"#,
        escape_html(csrf)
    )
}

pub(super) async fn offer(
    state: &TeamState,
    identity: Option<(i64, &[u8; 32])>,
    address: &VisibleTeamAddress,
    csrf: &str,
) -> Result<String, TeamError> {
    if !address.published || address.can_manage {
        return Ok(String::new());
    }
    let status = TeamApplicationService::new(state.invites.clone())
        .recruitment(identity, address.team_id)
        .await?;
    if let Some(id) = status.pending_id {
        return Ok(format!(
            r#"<div class="team-roster__actions" id="team-recruitment"><p>Заявка на рассмотрении.</p>{}</div>"#,
            action_form(
                address.team_id,
                "withdraw",
                Some(id),
                "Отозвать заявку",
                csrf
            )
        ));
    }
    if !status.can_apply {
        return Ok(String::new());
    }
    if identity.is_none() {
        return Ok(r#"<div class="team-roster__actions" id="team-recruitment"><p>Команда принимает заявки.</p><a class="ui-button" href="/login">Войти, чтобы вступить</a></div>"#.into());
    }
    Ok(format!(
        r#"<div class="team-roster__actions" id="team-recruitment"><p>Команда принимает заявки.</p>{}</div>"#,
        action_form(address.team_id, "apply", None, "Подать заявку", csrf)
    ))
}

pub(super) async fn owner_panel(
    state: &TeamState,
    actor: i64,
    digest: &[u8; 32],
    address: &VisibleTeamAddress,
    before: Option<i64>,
    csrf: &str,
) -> Result<String, TeamError> {
    if !address.is_owner {
        return Err(TeamError::Missing);
    }
    let service = TeamApplicationService::new(state.invites.clone());
    let status = service
        .recruitment(Some((actor, digest)), address.team_id)
        .await?;
    let rows = service
        .incoming(actor, digest, address.team_id, before)
        .await?;
    Ok(render_incoming(
        address,
        status.enabled,
        &rows,
        before,
        csrf,
    ))
}

fn render_incoming(
    address: &VisibleTeamAddress,
    enabled: bool,
    rows: &[TeamApplication],
    before: Option<i64>,
    csrf: &str,
) -> String {
    let team = address.team_id;
    let slug = escape_html(&address.canonical_slug);
    let (label, action, toggle) = if enabled {
        ("Приём заявок включён", "disable", "Закрыть приём")
    } else {
        ("Приём заявок выключен", "enable", "Открыть приём")
    };
    let mut html = format!(
        r#"<section class="team-roster" id="team-incoming-applications"><h2>Заявки на вступление</h2>
<p>{label}. Закрытие приёма не отменяет уже поданные заявки.</p>{}
<p>Вступление по заявке требует решения владельца.</p><ul class="team-roster__list">"#,
        action_form(team, action, None, toggle, csrf)
    );
    for row in rows.iter().take(PAGE_SIZE) {
        write!(
            html,
            r#"<li class="team-roster__row" data-team-application="{}"><strong>{}</strong><div class="team-roster__actions">{}{}</div></li>"#,
            row.id,
            escape_html(&row.applicant_name),
            action_form(team, "approve", Some(row.id), "Принять", csrf),
            action_form(team, "decline", Some(row.id), "Отклонить", csrf)
        )
        .expect("String");
    }
    if rows.is_empty() {
        html.push_str("<li>Нет ожидающих заявок.</li>");
    }
    html.push_str("</ul>");
    let root = format!("/teams/{slug}?tab=members");
    if before.is_some() {
        write!(html, r#"<a class="ui-button ui-button--ghost" href="{root}#team-incoming-applications">К началу заявок</a>"#).expect("String");
    }
    if rows.len() > PAGE_SIZE {
        write!(html, r#"<a class="ui-button ui-button--ghost" href="{root}&amp;applications_before={}#team-incoming-applications">Следующие заявки</a>"#, rows[PAGE_SIZE - 1].id).expect("String");
    }
    write!(
        html,
        r#"<details class="team-roster__leave"><summary class="ui-button ui-button--ghost">Пригласить участника</summary>
<form method="post" action="/me/teams/{team}/invites" class="auth-form">
<input type="hidden" name="csrf_token" value="{}">
<label>Электронная почта<input type="email" name="recipient_email" class="ui-input" maxlength="320" required></label>
<button class="ui-button" type="submit">Создать приглашение</button></form></details></section>"#,
        escape_html(csrf)
    )
    .expect("String");
    html
}

pub(super) async fn history(
    state: &TeamState,
    actor: i64,
    headers: &HeaderMap,
    before: Option<i64>,
    csrf: &str,
) -> Result<String, TeamError> {
    let token = state
        .cookies
        .session_token(headers)
        .ok_or(TeamError::Missing)?;
    let digest = session_token_digest(&token);
    let rows = TeamApplicationService::new(state.invites.clone())
        .outgoing(actor, &digest, before)
        .await?;
    Ok(render_history(&rows, before, csrf))
}

fn render_history(rows: &[TeamApplication], before: Option<i64>, csrf: &str) -> String {
    let mut html = String::from(
        r#"<section id="team-applications" class="me-section"><h2>Мои заявки на вступление</h2><ul class="team-roster__list">"#,
    );
    for row in rows.iter().take(PAGE_SIZE) {
        let label = match row.status.as_str() {
            "pending" => "На рассмотрении",
            "accepted" => "Принята",
            "declined" => "Отклонена",
            "withdrawn" => "Отозвана",
            "superseded" => "Закрыта: вступление по приглашению",
            _ => "Закрыта",
        };
        let control = if row.status == "pending" {
            action_form(
                row.team_id,
                "withdraw",
                Some(row.id),
                "Отозвать заявку",
                csrf,
            )
        } else {
            String::new()
        };
        write!(
            html,
            r#"<li class="team-roster__row" data-own-application="{}"><div class="team-roster__name"><strong>{}</strong><small>{label}</small></div>{control}</li>"#,
            row.id,
            escape_html(&row.team_name)
        )
        .expect("String");
    }
    if rows.is_empty() {
        html.push_str("<li>Заявок пока нет.</li>");
    }
    html.push_str("</ul>");
    if before.is_some() {
        write!(
            html,
            r#"<a class="ui-button ui-button--ghost" href="{HISTORY}">К началу заявок</a>"#
        )
        .expect("String");
    }
    if rows.len() > PAGE_SIZE {
        write!(html, r#"<a class="ui-button ui-button--ghost" href="/me/teams?before={}#team-applications">Следующие заявки</a>"#, rows[PAGE_SIZE - 1].id).expect("String");
    }
    html.push_str("</section>");
    html
}

pub(super) async fn save(
    State(state): State<TeamState>,
    Path(team_id): Path<i64>,
    headers: HeaderMap,
    Form(form): Form<ApplicationForm>,
) -> Response {
    if !state.cookies.same_origin(&headers) || !state.cookies.valid_csrf(&headers, &form.csrf_token)
    {
        return private_response(StatusCode::FORBIDDEN, &[]);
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
    let service = TeamApplicationService::new(state.invites.clone());
    let result = match (form.action.as_str(), form.application_id) {
        ("apply", None) => service.apply(actor, &digest, team_id).await.map(|_| ()),
        (action @ ("enable" | "disable"), None) => {
            service
                .set_enabled(actor, &digest, team_id, action == "enable")
                .await
        }
        (action @ ("approve" | "decline"), Some(id)) => {
            service
                .decide(actor, &digest, team_id, id, action == "approve")
                .await
        }
        ("withdraw", Some(id)) => service.withdraw(actor, &digest, team_id, id).await,
        _ => return team_error(TeamError::Invalid),
    };
    if let Err(error) = result {
        return team_error(error);
    }
    let destination = if matches!(form.action.as_str(), "apply" | "withdraw") {
        HISTORY.to_owned()
    } else {
        match PgTranslationTeams::new(state.accounts.pool().clone())
            .current_slug(actor, team_id)
            .await
        {
            Ok(slug) => format!("/teams/{slug}?tab=members#team-incoming-applications"),
            Err(_) => format!("/me/teams/{team_id}"),
        }
    };
    private_response(Redirect::to(&destination), &[])
}
