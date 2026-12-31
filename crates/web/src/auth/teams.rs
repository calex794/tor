//! S026: session-bound Team creation; Team is not a Book permission.
#![forbid(unsafe_code)]
use crate::{
    auth_cookies::{private_response, CookiePolicy},
    pages::{escape_html, layout},
};
use axum::{
    extract::{DefaultBodyLimit, Form, Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode},
    response::{Redirect, Response},
    routing::{get, post},
    Router,
};
use serde::Deserialize;
use std::fmt::Write;
use tor_accounts::{
    repositories::PgAccounts,
    services::security::{generate_session_token, session_token_digest},
};
use tor_books::{
    repositories::{
        translation_team_books::PgTeamBooks, translation_team_invites::PgTeamInvites,
        translation_teams::PgTranslationTeams,
    },
    services::translation_teams::{TeamError, TeamService},
};

mod analytics;
mod applications;
mod assignment;
mod canonical;
mod directory;
mod inbox;
mod members;
mod picker;
mod publication;
mod settings;
mod views;

#[derive(Clone)]
struct TeamState {
    accounts: PgAccounts,
    teams: TeamService,
    invites: PgTeamInvites,
    books: PgTeamBooks,
    cookies: CookiePolicy,
    media_enabled: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TeamForm {
    name: String,
    description: Option<String>,
    csrf_token: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct InviteForm {
    recipient_email: String,
    csrf_token: Option<String>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DecisionForm {
    csrf_token: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TeamBookForm {
    book_id: i64,
    csrf_token: Option<String>,
}

pub(super) fn router(accounts: PgAccounts, cookies: CookiePolicy, media_enabled: bool) -> Router {
    let state = TeamState {
        teams: TeamService::new(PgTranslationTeams::new(accounts.pool().clone())),
        invites: PgTeamInvites::new(accounts.pool().clone()),
        books: PgTeamBooks::new(accounts.pool().clone()),
        accounts,
        cookies,
        media_enabled,
    };
    Router::new()
        .route("/teams", get(directory::show))
        .route("/teams/{slug}", get(canonical::show))
        .route("/me/teams", get(index).post(create))
        .route("/me/books/{id}/settings/team", post(assignment::save))
        .route("/me/teams/{id}", get(detail))
        .route(
            "/me/teams/{id}/settings",
            post(settings::save).layer(DefaultBodyLimit::max(32 * 1024)),
        )
        .route("/me/teams/{id}/analytics", get(analytics::page))
        .route("/me/teams/{id}/analytics.csv", get(analytics::export))
        .route("/me/teams/{id}/books", get(books_page).post(add_book))
        .route("/me/teams/{id}/books/selection", post(picker::save))
        .route("/me/teams/{id}/publication", post(publication::save))
        .route("/me/teams/{id}/leave", post(members::leave))
        .route("/me/teams/{id}/applications", post(applications::save))
        .route("/me/teams/{id}/books/{book_id}/remove", post(remove_book))
        .route(
            "/me/teams/{id}/members/{member_id}/remove",
            post(remove_member),
        )
        .route("/me/teams/{id}/invites", post(invite))
        .route("/me/teams/invites/{token}", get(invite_page))
        .route("/me/teams/invites/{token}/accept", post(accept))
        .route("/me/teams/invites/{token}/decline", post(decline))
        .layer(DefaultBodyLimit::max(8 * 1024))
        .with_state(state)
}

async fn actor(state: &TeamState, headers: &HeaderMap) -> Result<i64, StatusCode> {
    let token = state
        .cookies
        .session_token(headers)
        .ok_or(StatusCode::UNAUTHORIZED)?;
    state
        .accounts
        .active_session_user(&session_token_digest(&token))
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        .ok_or(StatusCode::UNAUTHORIZED)
}

fn session_failure(status: StatusCode) -> Response {
    if status == StatusCode::UNAUTHORIZED {
        private_response(Redirect::to("/login"), &[])
    } else {
        private_response(status, &[])
    }
}
fn team_error(error: TeamError) -> Response {
    let status = match error {
        TeamError::Invalid => StatusCode::BAD_REQUEST,
        TeamError::Missing => StatusCode::NOT_FOUND,
        TeamError::Conflict => StatusCode::CONFLICT,
        TeamError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
    };
    private_response(status, &[])
}
fn page(title: &str, inner: &str, cookies: &[String]) -> Response {
    let mut response = private_response(layout(title, "Переводческие команды", inner), cookies);
    response.headers_mut().insert(
        "x-robots-tag",
        HeaderValue::from_static("noindex, nofollow, noarchive"),
    );
    response
}
async fn index(
    State(s): State<TeamState>,
    Query(query): Query<applications::HistoryQuery>,
    headers: HeaderMap,
) -> Response {
    let actor = match actor(&s, &headers).await {
        Ok(id) => id,
        Err(status) => return session_failure(status),
    };
    let Some(token) = s.cookies.session_token(&headers) else {
        return session_failure(StatusCode::UNAUTHORIZED);
    };
    let digest = session_token_digest(&token);
    let teams = match PgTranslationTeams::new(s.accounts.pool().clone())
        .workspace(actor, &digest, query.teams_before)
        .await
    {
        Ok(teams) => teams,
        Err(error) => return team_error(error),
    };
    let (csrf, cookies) = s.cookies.csrf_for_page(&headers);
    let history = match applications::history(&s, actor, &headers, query.before, &csrf).await {
        Ok(history) => history,
        Err(error) => return team_error(error),
    };
    let invitations = match inbox::panel(&s, actor, &headers, query.invite_before, &csrf).await {
        Ok(invitations) => invitations,
        Err(error) => return team_error(error),
    };
    page(
        "Мои команды",
        &views::index(&teams, query.teams_before, &csrf, &history, &invitations),
        &cookies,
    )
}

async fn create(
    State(s): State<TeamState>,
    headers: HeaderMap,
    Form(form): Form<TeamForm>,
) -> Response {
    if !s.cookies.same_origin(&headers)
        || !s
            .cookies
            .valid_csrf(&headers, form.csrf_token.as_deref().unwrap_or(""))
    {
        return private_response(StatusCode::FORBIDDEN, &[]);
    }
    let actor = match actor(&s, &headers).await {
        Ok(id) => id,
        Err(status) => return session_failure(status),
    };
    let owner = match s.teams.for_owner(actor) {
        Ok(owner) => owner,
        Err(error) => return team_error(error),
    };
    match owner
        .create(&form.name, form.description.as_deref().unwrap_or(""))
        .await
    {
        Ok(team) => private_response(Redirect::to(&format!("/me/teams/{}", team.id)), &[]),
        Err(error) => team_error(error),
    }
}

async fn detail(
    State(s): State<TeamState>,
    Path(team_id): Path<i64>,
    headers: HeaderMap,
) -> Response {
    let actor = match actor(&s, &headers).await {
        Ok(id) => id,
        Err(status) => return session_failure(status),
    };
    let owner = match s.teams.for_owner(actor) {
        Ok(owner) => owner,
        Err(error) => return team_error(error),
    };
    let slug = match PgTranslationTeams::new(s.accounts.pool().clone())
        .current_slug(actor, team_id)
        .await
    {
        Ok(slug) => slug,
        Err(error) => return team_error(error),
    };
    match owner.get(team_id).await {
        Ok(team) => {
            let members = match s.books.members(actor, team_id).await {
                Ok(members) => members,
                Err(error) => return team_error(error),
            };
            let (csrf, cookies) = s.cookies.csrf_for_page(&headers);
            page(
                "Команда",
                &views::owner_detail(&team, &members, &csrf, &slug),
                &cookies,
            )
        }
        Err(TeamError::Missing) => match s.invites.member_team(actor, team_id).await {
            Ok(name) => {
                let (csrf, cookies) = s.cookies.csrf_for_page(&headers);
                page(
                    "Команда",
                    &views::member_detail(&name, team_id, &csrf, &slug),
                    &cookies,
                )
            }
            Err(error) => team_error(error),
        },
        Err(error) => team_error(error),
    }
}

/// The invitation appears in the recipient inbox; the legacy link is optional.
async fn invite(
    State(s): State<TeamState>,
    Path(team_id): Path<i64>,
    headers: HeaderMap,
    Form(form): Form<InviteForm>,
) -> Response {
    if !s.cookies.same_origin(&headers)
        || !s
            .cookies
            .valid_csrf(&headers, form.csrf_token.as_deref().unwrap_or(""))
    {
        return private_response(StatusCode::FORBIDDEN, &[]);
    }
    let owner = match actor(&s, &headers).await {
        Ok(id) => id,
        Err(status) => return session_failure(status),
    };
    let Some(session) = s.cookies.session_token(&headers) else {
        return session_failure(StatusCode::UNAUTHORIZED);
    };
    let digest = session_token_digest(&session);
    let token = generate_session_token();
    if let Err(error) = s
        .invites
        .invite_for_session(owner, &digest, team_id, &form.recipient_email, &token)
        .await
    {
        return team_error(error);
    }
    let link = format!("/me/teams/invites/{token}");
    let content = format!(
        r#"<section class="book-section-card" aria-labelledby="team-invite-title">
        <h1 class="ui-page-header__title" id="team-invite-title">Приглашение создано</h1>
        <p>Приглашение автоматически появится в разделе «Мои команды» адресата. Оно действует семь дней и не даёт прав на книги.</p>
        <details><summary>Дополнительная ссылка приглашения</summary>
        <a class="ui-button ui-button--ghost" rel="noreferrer" href="{}">Ссылка приглашения</a></details>
        <div class="ui-form-actions">
        <a class="ui-button ui-button--primary" href="/me/teams/{team_id}">Вернуться к команде</a>
        </div></section>"#,
        escape_html(&link),
    );
    let workspace = crate::pages::account_workspace(
        "/me/teams",
        form.csrf_token.as_deref().unwrap_or(""),
        "author-workspace team-workspace",
        &content,
    );
    crate::header_nav::with_verified_header(|| page("Приглашение", &workspace, &[]))
}

async fn invite_page(
    State(s): State<TeamState>,
    Path(token): Path<String>,
    headers: HeaderMap,
) -> Response {
    let recipient = match actor(&s, &headers).await {
        Ok(id) => id,
        Err(status) => return session_failure(status),
    };
    let invite = match s.invites.detail(recipient, &token).await {
        Ok(value) => value,
        Err(error) => return team_error(error),
    };
    let (csrf, cookies) = s.cookies.csrf_for_page(&headers);
    let content = if invite.state == "pending" {
        format!(
            "<form method=\"post\" action=\"/me/teams/invites/{}/accept\" class=\"author-editor__actions\">\
             <input type=\"hidden\" name=\"csrf_token\" value=\"{}\">\
             <button type=\"submit\" class=\"ui-button\">Принять</button></form>\
             <form method=\"post\" action=\"/me/teams/invites/{}/decline\" class=\"author-editor__actions\">\
             <input type=\"hidden\" name=\"csrf_token\" value=\"{}\">\
             <button type=\"submit\" class=\"ui-button ui-button--ghost\">Отклонить</button></form>",
            token,
            escape_html(&csrf),
            token,
            escape_html(&csrf)
        )
    } else {
        format!("<p>Приглашение: {}</p>", escape_html(&invite.state))
    };
    page(
        "Приглашение в команду",
        &crate::pages::account_workspace(
            "/me/teams",
            &csrf,
            "author-workspace team-workspace",
            &format!(
                r#"<header class="ui-page-header"><div class="ui-page-header__content"><h1 class="ui-page-header__title">Приглашение в команду {}</h1></div></header><section class="book-section-card" aria-label="Приглашение">{}</section>"#,
                escape_html(&invite.team_name),
                content
            ),
        ),
        &cookies,
    )
}

async fn accept(
    State(s): State<TeamState>,
    Path(token): Path<String>,
    headers: HeaderMap,
    Form(form): Form<DecisionForm>,
) -> Response {
    if !s.cookies.same_origin(&headers)
        || !s
            .cookies
            .valid_csrf(&headers, form.csrf_token.as_deref().unwrap_or(""))
    {
        return private_response(StatusCode::FORBIDDEN, &[]);
    }
    let recipient = match actor(&s, &headers).await {
        Ok(id) => id,
        Err(status) => return session_failure(status),
    };
    let Some(session) = s.cookies.session_token(&headers) else {
        return session_failure(StatusCode::UNAUTHORIZED);
    };
    let digest = session_token_digest(&session);
    match s
        .invites
        .decide_for_session(recipient, &digest, &token, true)
        .await
    {
        Ok(_) => private_response(Redirect::to("/me/teams"), &[]),
        Err(error) => team_error(error),
    }
}

async fn decline(
    State(s): State<TeamState>,
    Path(token): Path<String>,
    headers: HeaderMap,
    Form(form): Form<DecisionForm>,
) -> Response {
    if !s.cookies.same_origin(&headers)
        || !s
            .cookies
            .valid_csrf(&headers, form.csrf_token.as_deref().unwrap_or(""))
    {
        return private_response(StatusCode::FORBIDDEN, &[]);
    }
    let recipient = match actor(&s, &headers).await {
        Ok(id) => id,
        Err(status) => return session_failure(status),
    };
    let Some(session) = s.cookies.session_token(&headers) else {
        return session_failure(StatusCode::UNAUTHORIZED);
    };
    let digest = session_token_digest(&session);
    match s
        .invites
        .decide_for_session(recipient, &digest, &token, false)
        .await
    {
        Ok(_) => private_response(Redirect::to("/me/teams"), &[]),
        Err(error) => team_error(error),
    }
}

/// S028: independent Team + Book gate; a linked book grants no reading rights.
async fn books_page(
    State(s): State<TeamState>,
    Path(team_id): Path<i64>,
    headers: HeaderMap,
) -> Response {
    let actor = match actor(&s, &headers).await {
        Ok(id) => id,
        Err(status) => return session_failure(status),
    };
    let view = match s.books.view(actor, team_id).await {
        Ok(view) => view,
        Err(error) => return team_error(error),
    };
    let (csrf, cookies) = s.cookies.csrf_for_page(&headers);
    let mut html = format!(
        r#"<header class="ui-page-header"><div class="ui-page-header__content">
         <h1 class="ui-page-header__title">Книги команды</h1>
         <p class="ui-page-header__text">Список проектов команды. Права на главы и владение книгами управляются отдельно.</p></div>
         <a class="ui-button ui-button--ghost" href="/me/teams/{team_id}">Вернуться к команде</a></header>
         <section class="book-section-card"><h2>Проекты команды</h2>"#,
    );
    if view.linked.is_empty() {
        html.push_str(r#"<p class="ui-empty-state__text">Книги пока не привязаны.</p>"#);
    } else {
        html.push_str("<ul>");
    }
    for book in &view.linked {
        write!(html, "<li>{}", escape_html(&book.title)).expect("HTML");
        if view.is_owner {
            write!(
                html,
                "<form class=\"author-editor__actions\" method=\"post\" action=\"/me/teams/{}/books/{}/remove\">\
                 <input type=\"hidden\" name=\"csrf_token\" value=\"{}\">\
                 <button class=\"ui-button ui-button--ghost\" type=\"submit\">Убрать из команды</button></form>",
                team_id,
                book.id,
                escape_html(&csrf)
            )
            .expect("HTML");
        }
        html.push_str("</li>");
    }
    if !view.linked.is_empty() {
        html.push_str("</ul>");
    }
    html.push_str(
        "</section><section class=\"book-section-card\"><h2>Добавить собственную книгу</h2>",
    );
    if view.candidates.is_empty() {
        html.push_str("<p>Нет доступных книг с подтверждённой ролью владельца.</p>");
    } else {
        write!(
            html,
            "<form class=\"auth-form\" method=\"post\" action=\"/me/teams/{team_id}/books\">\
             <label for=\"team-book-id\">Выберите книгу</label><select class=\"ui-select\" id=\"team-book-id\" name=\"book_id\" required>"
        )
        .expect("HTML");
        for book in &view.candidates {
            write!(
                html,
                "<option value=\"{}\">{}</option>",
                book.id,
                escape_html(&book.title)
            )
            .expect("HTML");
        }
        write!(
            html,
            "</select><input type=\"hidden\" name=\"csrf_token\" value=\"{}\">\
             <button class=\"ui-button\" type=\"submit\">Привязать книгу</button></form>",
            escape_html(&csrf)
        )
        .expect("HTML");
    }
    html.push_str("</section>");
    html.push_str(&publication::controls(&s, actor, team_id, &headers, &csrf).await);
    let content = views::shell(&format!("/me/teams/{team_id}/books"), &csrf, &html);
    page("Книги команды", &content, &cookies)
}

async fn add_book(
    State(s): State<TeamState>,
    Path(team_id): Path<i64>,
    headers: HeaderMap,
    Form(form): Form<TeamBookForm>,
) -> Response {
    if !s.cookies.same_origin(&headers)
        || !s
            .cookies
            .valid_csrf(&headers, form.csrf_token.as_deref().unwrap_or(""))
    {
        return private_response(StatusCode::FORBIDDEN, &[]);
    }
    let actor = match actor(&s, &headers).await {
        Ok(id) => id,
        Err(status) => return session_failure(status),
    };
    match s.books.attach(actor, team_id, form.book_id).await {
        Ok(()) => private_response(Redirect::to(&format!("/me/teams/{team_id}/books")), &[]),
        Err(error) => team_error(error),
    }
}

async fn remove_book(
    State(s): State<TeamState>,
    Path((team_id, book_id)): Path<(i64, i64)>,
    headers: HeaderMap,
    Form(form): Form<DecisionForm>,
) -> Response {
    if !s.cookies.same_origin(&headers)
        || !s
            .cookies
            .valid_csrf(&headers, form.csrf_token.as_deref().unwrap_or(""))
    {
        return private_response(StatusCode::FORBIDDEN, &[]);
    }
    let actor = match actor(&s, &headers).await {
        Ok(id) => id,
        Err(status) => return session_failure(status),
    };
    match s.books.detach(actor, team_id, book_id).await {
        Ok(()) => private_response(Redirect::to(&format!("/me/teams/{team_id}/books")), &[]),
        Err(error) => team_error(error),
    }
}

async fn remove_member(
    State(s): State<TeamState>,
    Path((team_id, member_id)): Path<(i64, i64)>,
    headers: HeaderMap,
    Form(form): Form<members::RemoveForm>,
) -> Response {
    if !s.cookies.same_origin(&headers)
        || !s
            .cookies
            .valid_csrf(&headers, form.csrf_token.as_deref().unwrap_or(""))
    {
        return private_response(StatusCode::FORBIDDEN, &[]);
    }
    let actor = match actor(&s, &headers).await {
        Ok(id) => id,
        Err(status) => return session_failure(status),
    };
    if form.roster_after.is_some_and(|after| after < 0) {
        return team_error(TeamError::Invalid);
    }
    match s.books.remove_member(actor, team_id, member_id).await {
        Ok(()) => members::return_to_roster(&s, actor, team_id, form.roster_after).await,
        Err(error) => team_error(error),
    }
}
