//! Publication is a separate, explicit action on the private Team books page.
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
use tor_books::repositories::translation_team_publication::PgTeamPublication;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PublicationForm {
    csrf_token: String,
    action: String,
    book_id: Option<i64>,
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
    let repo = PgTeamPublication::new(s.accounts.pool().clone());
    let result = match (form.action.as_str(), form.book_id) {
        (action @ ("team_public" | "team_private"), None) => {
            let public = action == "team_public";
            repo.set_team_public(actor, &digest, team_id, public).await
        }
        (action @ ("credit_public" | "credit_private"), Some(book)) => {
            let public = action == "credit_public";
            repo.set_book_credit(actor, &digest, team_id, book, public)
                .await
        }
        _ => return private_response(StatusCode::BAD_REQUEST, &[]),
    };
    match result {
        Ok(()) => private_response(Redirect::to(&format!("/me/teams/{team_id}/books")), &[]),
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
        r#"<section class="book-section-card" aria-labelledby="team-publication-heading"><h2 id="team-publication-heading">Публичная команда и проекты</h2><p>Название команды публикует только её владелец. Связь с книгой отдельно разрешает её владелец. Состав команды, приглашения и аналитика остаются закрытыми.</p>"#,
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
    for (book, title, public) in data.credits {
        let (action, label) = if public {
            ("credit_private", "Скрыть связь книги с командой")
        } else {
            ("credit_public", "Разрешить публичную связь книги")
        };
        write!(
            html,
            r#"<article class="author-workspace__book"><h3>{}</h3><form method="post" class="author-editor__actions" action="/me/teams/{team}/publication"><input type="hidden" name="csrf_token" value="{csrf}"><input type="hidden" name="action" value="{action}"><input type="hidden" name="book_id" value="{book}"><button type="submit" class="ui-button ui-button--ghost">{label}</button></form></article>"#,
            escape_html(&title)
        )
        .expect("String");
    }
    html.push_str("</section>");
    html
}
