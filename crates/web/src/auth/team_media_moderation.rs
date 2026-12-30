//! TEAM-04C3B: live-role review queue for Team cover/banner replacements.
use super::{deny, AuthState};
use crate::{
    auth_cookies::private_response,
    author_cover_http::team_media::{image_response, read_verified},
    pages::{self, escape_html},
};
use axum::{
    extract::{Form, Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{Redirect, Response},
    routing::{get, post},
    Router,
};
use serde::Deserialize;
use std::fmt::Write;
use tor_accounts::services::security::session_token_digest;
use tor_books::repositories::{translation_team_media::PgTeamMedia, translation_teams::TeamError};

const QUEUE: &str = "/moderation/teams/media";

#[derive(Deserialize, Default)]
struct QueueQuery {
    after: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DecisionForm {
    csrf_token: String,
    action: String,
    reason: Option<String>,
}

pub(super) fn routes() -> Router<AuthState> {
    Router::new()
        .route("/moderation/teams/media", get(queue))
        .route("/moderation/teams/media/{id}/preview", get(preview))
        .route("/moderation/teams/media/{id}/decision", post(decide))
}

async fn actor(state: &AuthState, headers: &HeaderMap) -> Result<([u8; 32], bool), StatusCode> {
    let token = state
        .cookies
        .session_token(headers)
        .ok_or(StatusCode::UNAUTHORIZED)?;
    let digest = session_token_digest(&token);
    let actor = state
        .accounts
        .session_actor(&digest)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        .ok_or(StatusCode::UNAUTHORIZED)?;
    if !(actor.moderator || actor.administrator) {
        return Err(StatusCode::FORBIDDEN);
    }
    Ok((digest, actor.administrator))
}

fn error(error: TeamError) -> Response {
    deny(match error {
        TeamError::Invalid => StatusCode::BAD_REQUEST,
        TeamError::Missing => StatusCode::NOT_FOUND,
        TeamError::Conflict => StatusCode::CONFLICT,
        TeamError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
    })
}

async fn queue(
    State(state): State<AuthState>,
    Query(query): Query<QueueQuery>,
    headers: HeaderMap,
) -> Response {
    let (digest, administrator) = match actor(&state, &headers).await {
        Ok(identity) => identity,
        Err(status) => return deny(status),
    };
    let after = query.after.unwrap_or(0);
    let rows = match PgTeamMedia::new(state.accounts.pool().clone())
        .review_queue(&digest, after, 41)
        .await
    {
        Ok(rows) => rows,
        Err(failure) => return error(failure),
    };
    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
    let csrf = escape_html(&csrf);
    let nav = pages::admin_shell::moderation_navigation(
        QUEUE,
        &pages::admin_shell::AttentionCounts::default(),
        false,
    );
    let mut html = format!(
        r#"<section class="me-page moderation-workspace"><div class="container">
<h1>Изображения команд</h1>{nav}
<p>Одобрение заменяет прежнее изображение. Собственные изображения не доступны для проверки.</p>"#
    );
    if state.cover_preview_storage.is_none() {
        html.push_str("<p>Хранилище изображений отключено. Одобрение недоступно.</p>");
    }
    if rows.is_empty() {
        html.push_str(r#"<p class="admin-report-empty">Нет изображений на проверке.</p>"#);
    }
    for item in rows.iter().take(40) {
        let id = item.id;
        let team = escape_html(&item.team_name);
        let (kind, width, height) = if item.kind == "banner" {
            ("Баннер", 320, 80)
        } else {
            ("Обложка", 120, 180)
        };
        write!(
            html,
            r#"<article class="admin-record" data-team-media-candidate="{id}">
<h2>Команда №{} · {team} · {kind}</h2>
<a href="{QUEUE}/{id}/preview"><img src="{QUEUE}/{id}/preview" alt="{kind} команды" width="{width}" height="{height}" loading="lazy" style="max-width:100%;height:auto"></a>
<form action="{QUEUE}/{id}/decision" method="post" class="admin-form">
<input type="hidden" name="csrf_token" value="{csrf}">
<label for="team-media-reason-{id}">Причина отклонения</label>
<textarea class="ui-textarea" id="team-media-reason-{id}" maxlength="2000" name="reason" rows="2"></textarea>
<div class="moderation-review-actions">
<button class="ui-button" type="submit" name="action" value="approve"{}>Одобрить</button>
<button class="ui-button ui-button--ghost" type="submit" name="action" value="reject">Отклонить</button></div>
</form></article>"#,
            item.team_id,
            if state.cover_preview_storage.is_none() {
                " disabled"
            } else {
                ""
            }
        )
        .expect("String");
    }
    if after > 0 {
        write!(html, r#"<p><a href="{QUEUE}">К началу очереди</a></p>"#).expect("String");
    }
    if rows.len() > 40 {
        write!(
            html,
            r#"<p><a href="{QUEUE}?after={}">Следующие изображения</a></p>"#,
            rows[39].id
        )
        .expect("String");
    }
    html.push_str("</div></section>");
    private_response(
        pages::admin_shell::moderation_layout(
            administrator,
            QUEUE,
            "Изображения команд",
            "Закрытая очередь проверки изображений команд",
            &html,
        ),
        &cookies,
    )
}

async fn preview(
    State(state): State<AuthState>,
    Path(id): Path<i64>,
    headers: HeaderMap,
) -> Response {
    let (digest, _) = match actor(&state, &headers).await {
        Ok(identity) => identity,
        Err(status) => return deny(status),
    };
    let repo = PgTeamMedia::new(state.accounts.pool().clone());
    let pending = match repo.review_candidate(&digest, id).await {
        Ok(candidate) => candidate,
        Err(failure) => return error(failure),
    };
    let Some(storage) = state.cover_preview_storage.as_ref() else {
        return deny(StatusCode::SERVICE_UNAVAILABLE);
    };
    let bytes = match read_verified(storage.as_ref(), &pending).await {
        Ok(bytes) => bytes,
        Err(status) => return deny(status),
    };
    match repo.review_candidate(&digest, id).await {
        Ok(current) if current == pending => image_response(bytes),
        Ok(_) => deny(StatusCode::NOT_FOUND),
        Err(failure) => error(failure),
    }
}

async fn decide(
    State(state): State<AuthState>,
    Path(id): Path<i64>,
    headers: HeaderMap,
    Form(form): Form<DecisionForm>,
) -> Response {
    if !state.cookies.same_origin(&headers) || !state.cookies.valid_csrf(&headers, &form.csrf_token)
    {
        return deny(StatusCode::FORBIDDEN);
    }
    let (digest, _) = match actor(&state, &headers).await {
        Ok(identity) => identity,
        Err(status) => return deny(status),
    };
    let approve = match form.action.as_str() {
        "approve" => true,
        "reject" => false,
        _ => return deny(StatusCode::BAD_REQUEST),
    };
    let reason = form.reason.as_deref().unwrap_or("").trim();
    if reason.chars().count() > 2000 || (!approve && reason.is_empty()) {
        return deny(StatusCode::BAD_REQUEST);
    }
    let repo = PgTeamMedia::new(state.accounts.pool().clone());
    let pending = match repo.review_candidate(&digest, id).await {
        Ok(candidate) => candidate,
        Err(failure) => return error(failure),
    };
    if approve {
        let Some(storage) = state.cover_preview_storage.as_ref() else {
            return deny(StatusCode::SERVICE_UNAVAILABLE);
        };
        if let Err(status) = read_verified(storage.as_ref(), &pending).await {
            return deny(status);
        }
    }
    // The repository repeats role, independent reviewer and exact pending
    // state checks in the atomic approval/replacement transaction.
    match repo.review(&digest, id, approve, reason).await {
        Ok(()) => private_response(Redirect::to(QUEUE), &[]),
        Err(failure) => error(failure),
    }
}
