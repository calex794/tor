//! Publication is a separate, explicit action on the private Team books page.
use super::{members, session_failure, team_error, TeamState};
use crate::{auth_cookies::private_response, pages::escape_html};
use axum::{
    extract::{Form, Path, State},
    http::{HeaderMap, StatusCode},
    response::{Redirect, Response},
};
use serde::Deserialize;
use std::fmt::Write;
use tor_accounts::services::security::session_token_digest;
use tor_books::repositories::translation_team_publication::PgTeamPublication;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PublicationForm {
    csrf_token: String,
    action: String,
    book_id: Option<i64>,
    member_id: Option<i64>,
    roster_after: Option<i64>,
}

pub(super) async fn save(
    State(s): State<TeamState>,
    Path(team_id): Path<i64>,
    headers: HeaderMap,
    Form(form): Form<PublicationForm>,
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
    if form.roster_after.is_some_and(|after| after < 0)
        || (form.roster_after.is_some() && !form.action.starts_with("member"))
    {
        return private_response(StatusCode::BAD_REQUEST, &[]);
    }
    let repo = PgTeamPublication::new(s.accounts.pool().clone());
    let result = match (form.action.as_str(), form.book_id, form.member_id) {
        (action @ ("team_public" | "team_private"), None, None) => {
            let public = action == "team_public";
            repo.set_team_public(actor, &digest, team_id, public).await
        }
        (action @ ("credit_public" | "credit_private"), Some(book), None) => {
            let public = action == "credit_public";
            repo.set_book_credit(actor, &digest, team_id, book, public)
                .await
        }
        (action @ ("book_hide" | "book_show"), Some(book), None) => {
            let hidden = action == "book_hide";
            repo.set_book_hidden(actor, &digest, team_id, book, hidden)
                .await
        }
        (action @ ("member_public" | "member_private"), None, Some(member)) => {
            let public = action == "member_public";
            repo.set_member_visibility(actor, &digest, team_id, Some(member), public)
                .await
        }
        (action @ ("members_public" | "members_private"), None, None) => {
            let public = action == "members_public";
            repo.set_member_visibility(actor, &digest, team_id, None, public)
                .await
        }
        _ => return private_response(StatusCode::BAD_REQUEST, &[]),
    };
    let destination = if form.action.starts_with("member") {
        format!("/me/teams/{team_id}")
    } else {
        format!("/me/teams/{team_id}/books")
    };
    match result {
        Ok(()) if form.action.starts_with("member") => {
            members::return_to_roster(&s, actor, team_id, form.roster_after).await
        }
        Ok(()) => private_response(Redirect::to(&destination), &[]),
        Err(error) => team_error(error),
    }
}

pub(super) async fn controls(
    state: &TeamState,
    actor: i64,
    team: i64,
    headers: &HeaderMap,
    csrf: &str,
) -> String {
    let Some(token) = state.cookies.session_token(headers) else {
        return String::new();
    };
    let digest = session_token_digest(&token);
    let repo = PgTeamPublication::new(state.accounts.pool().clone());
    let Ok(data) = repo.controls(actor, &digest, team).await else {
        return String::new();
    };
    if data.team_public.is_none() && data.credits.is_empty() {
        return String::new();
    }
    let mut html = String::from(
        r#"<section class="book-section-card" aria-labelledby="team-publication-heading"><h2 id="team-publication-heading">Публичная команда и проекты</h2><p>Название команды публикует только её владелец. Связь с книгой отдельно разрешает её владелец. Видимость книги в команде и публичная связь с её названием настраиваются отдельно.</p>"#,
    );
    let csrf = escape_html(csrf);
    if let Some(public) = data.team_public {
        let (action, label) = if public {
            ("team_private", "Скрыть название команды")
        } else {
            ("team_public", "Опубликовать название команды")
        };
        write!(
            html,
            r#"<form method="post" class="author-editor__actions" action="/me/teams/{team}/publication"><input type="hidden" name="csrf_token" value="{csrf}"><input type="hidden" name="action" value="{action}"><button type="submit" class="ui-button">{label}</button></form>"#
        )
        .expect("String");
    }
    for (book, title, public, hidden) in data.credits {
        let (action, label) = if public {
            ("credit_private", "Скрыть связь книги с командой")
        } else {
            ("credit_public", "Разрешить публичную связь книги")
        };
        let (visibility_action, visibility_label) = if hidden {
            ("book_show", "Показывать книгу в команде")
        } else {
            ("book_hide", "Скрыть книгу в команде")
        };
        write!(
            html,
            r#"<article class="author-workspace__book"><h3>{}</h3><form method="post" class="author-editor__actions" action="/me/teams/{team}/publication"><input type="hidden" name="csrf_token" value="{csrf}"><input type="hidden" name="action" value="{action}"><input type="hidden" name="book_id" value="{book}"><button type="submit" class="ui-button ui-button--ghost">{label}</button></form><form method="post" class="author-editor__actions" action="/me/teams/{team}/publication"><input type="hidden" name="csrf_token" value="{csrf}"><input type="hidden" name="action" value="{visibility_action}"><input type="hidden" name="book_id" value="{book}"><button type="submit" class="ui-button ui-button--ghost">{visibility_label}</button></form></article>"#,
            escape_html(&title)
        )
        .expect("String");
    }
    html.push_str("</section>");
    html
}
