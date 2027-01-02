//! H-04/S028: reviewed assignment and removal of the single active Team.
use super::{
    deny,
    owner_bulk_plan::{page, parse_ids, valid_key, Plan, ReviewedPlans},
    session_user, AuthState,
};
use crate::pages;
use axum::{
    extract::{DefaultBodyLimit, Form, State},
    http::{HeaderMap, StatusCode},
    response::Response,
    routing::post,
    Router,
};
use serde::Deserialize;
use std::{fmt::Write, time::Instant};
use tor_accounts::services::security::{generate_session_token, session_token_digest};
use tor_books::{
    repositories::translation_team_books::{
        PgTeamBooks, MAX_OWNER_TEAM_BATCH, MAX_OWNER_TEAM_CHOICES,
    },
    services::{
        owned_book_list::{resolve_owned_book_selection, OwnedBookSelectionMode},
        translation_teams::{TeamAssignmentChange, TeamAssignmentService, TeamError},
    },
};

pub(in crate::auth) type OwnerTeamPlans = ReviewedPlans<Option<i64>, (i64, Option<i64>)>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TeamForm {
    action: String,
    csrf_token: String,
    snapshot: Option<String>,
    mode: Option<String>,
    ids: Option<String>,
    target_team_id: Option<i64>,
    plan: Option<String>,
}

pub(super) fn routes() -> Router<AuthState> {
    Router::new().route(
        "/me/books/bulk-team",
        post(submit).layer(DefaultBodyLimit::max(400 * 1024)),
    )
}

async fn submit(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Form(form): Form<TeamForm>,
) -> Response {
    if !state.cookies.same_origin(&headers) || !state.cookies.valid_csrf(&headers, &form.csrf_token)
    {
        return deny(StatusCode::FORBIDDEN);
    }
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(status) => return deny(status),
    };
    let Some(token) = state.cookies.session_token(&headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    let digest = session_token_digest(&token);
    let now = Instant::now();
    let service = TeamAssignmentService::new(PgTeamBooks::new(state.accounts.pool().clone()));
    if form.action == "apply" {
        if form.snapshot.is_some()
            || form.mode.is_some()
            || form.ids.is_some()
            || form.target_team_id.is_some()
        {
            return deny(StatusCode::BAD_REQUEST);
        }
        let Some(key) = form.plan.as_deref().filter(|key| valid_key(key)) else {
            return deny(StatusCode::BAD_REQUEST);
        };
        let plan = match state.owner_team_plans.take(actor, &digest, key, now) {
            Ok(Some(plan)) => plan,
            Ok(None) => return expired(),
            Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
        };
        let mut success = 0;
        let mut skipped = plan.skipped;
        let mut failed = 0;
        for (book, expected_team_id) in plan.changes {
            let change = TeamAssignmentChange {
                expected_team_id,
                target_team_id: plan.change,
                confirm_transfer: true,
            };
            match service.assign_owned(actor, &digest, book, change).await {
                Ok(()) => success += 1,
                Err(TeamError::Missing | TeamError::Conflict | TeamError::Invalid) => skipped += 1,
                Err(TeamError::Unavailable) => failed += 1,
            }
        }
        return page(
            "Результат изменения команд",
            &format!("<p>Успешно: {success}. Пропущено: {skipped}. Ошибок: {failed}.</p>"),
            StatusCode::OK,
            &[],
        );
    }
    if !matches!(form.action.as_str(), "choose" | "preview") || form.plan.is_some() {
        return deny(StatusCode::BAD_REQUEST);
    }
    if (form.action == "choose" && form.target_team_id.is_some())
        || (form.action == "preview" && form.target_team_id.is_none_or(|id| id < 0))
    {
        return deny(StatusCode::BAD_REQUEST);
    }
    let Some(snapshot) = form.snapshot.as_deref().filter(|key| valid_key(key)) else {
        return deny(StatusCode::BAD_REQUEST);
    };
    let mode = match form.mode.as_deref() {
        Some("explicit") => OwnedBookSelectionMode::Explicit,
        Some("all_except") => OwnedBookSelectionMode::AllExcept,
        _ => return deny(StatusCode::BAD_REQUEST),
    };
    let Some(ids) = form.ids.as_deref().and_then(parse_ids) else {
        return deny(StatusCode::BAD_REQUEST);
    };
    let order = match state
        .owner_snapshots
        .find(actor, &digest, Some(snapshot), None, now)
    {
        Ok(Some(order)) => order,
        Ok(None) => return expired(),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let Some(selected) = resolve_owned_book_selection(&order.bulk_ids, mode, &ids) else {
        return deny(StatusCode::BAD_REQUEST);
    };
    if selected.is_empty() || selected.len() > MAX_OWNER_TEAM_BATCH {
        return page(
            "Выберите от 1 до 100 книг",
            "<p>Предел первой версии массовой команды — 100 книг за подтверждение.</p>",
            StatusCode::BAD_REQUEST,
            &[],
        );
    }
    let preview = match service
        .preview_owned_team_batch(actor, &digest, &selected)
        .await
    {
        Ok(preview) => preview,
        Err(TeamError::Missing) => return deny(StatusCode::FORBIDDEN),
        Err(TeamError::Invalid) => return deny(StatusCode::BAD_REQUEST),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    if form.action == "choose" {
        if preview.teams.len() > MAX_OWNER_TEAM_CHOICES {
            return page(
                "Слишком много доступных команд",
                "<p>В первой версии список выбора ограничен 200 командами. Используйте свойства книги.</p>",
                StatusCode::CONFLICT,
                &[],
            );
        }
        let mut options = String::from(r#"<option value="0">Без команды</option>"#);
        for team in preview.teams {
            write!(
                options,
                r#"<option value="{}">{}</option>"#,
                team.id,
                pages::escape_html(&team.name)
            )
            .expect("String");
        }
        // Carry only the already resolved, bounded set to the preview step.
        // Do not re-evaluate the current filter or include newly inserted books.
        let ids = selected
            .iter()
            .map(i64::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let body = format!(
            r#"<p>Выбрано книг: {}. Укажите новую команду или снимите привязку.</p>
<form class="auth-form" method="post" action="/me/books/bulk-team">
<input type="hidden" name="action" value="preview"><input type="hidden" name="csrf_token" value="{}">
<input type="hidden" name="snapshot" value="{}"><input type="hidden" name="mode" value="explicit">
<input type="hidden" name="ids" value="{}">
<label>Команда <select name="target_team_id" required>{options}</select></label>
<button class="ui-button" type="submit">Предпросмотр</button></form>"#,
            selected.len(),
            pages::escape_html(&form.csrf_token),
            pages::escape_html(snapshot),
            pages::escape_html(&ids),
        );
        return page("Изменить команду книг", &body, StatusCode::OK, &[]);
    }
    let target = form.target_team_id.filter(|id| *id != 0);
    let target_name = match target {
        None => "Без команды",
        Some(id) => match preview.teams.iter().find(|team| team.id == id) {
            Some(team) => team.name.as_str(),
            None => return deny(StatusCode::FORBIDDEN),
        },
    };
    let mut list = String::new();
    let mut changes = Vec::new();
    let mut transfers = 0;
    for book in preview.books {
        if book.current_team_id == target {
            continue;
        }
        if book.current_team_id.is_some() && target.is_some() {
            transfers += 1;
        }
        changes.push((book.id, book.current_team_id));
        write!(
            list,
            "<li>{}: {} → {}</li>",
            pages::escape_html(&book.title),
            pages::escape_html(book.current_team_name.as_deref().unwrap_or("Без команды")),
            pages::escape_html(target_name),
        )
        .expect("String");
    }
    let count = changes.len();
    let skipped = selected.len() - count;
    let mut body = format!(
        "<p>Будет изменено: {count}. Пропущено: {skipped}. Переносов в другую команду: {transfers}.</p><p>Владелец книги, права и доходы не меняются.</p><ul>{list}</ul>"
    );
    if count > 0 {
        let key = generate_session_token();
        if state
            .owner_team_plans
            .insert(Plan {
                key: key.clone(),
                actor,
                digest,
                created: now,
                change: target,
                changes,
                skipped,
            })
            .is_err()
        {
            return deny(StatusCode::SERVICE_UNAVAILABLE);
        }
        write!(
            body,
            r#"<form method="post" action="/me/books/bulk-team"><input type="hidden" name="action" value="apply"><input type="hidden" name="csrf_token" value="{}"><input type="hidden" name="plan" value="{}"><button class="ui-button" type="submit">Подтвердить назначение, снятие или перенос {count} книг</button></form>"#,
            pages::escape_html(&form.csrf_token),
            pages::escape_html(&key),
        ).expect("String");
    }
    page("Предпросмотр изменения команд", &body, StatusCode::OK, &[])
}

fn expired() -> Response {
    page(
        "Предпросмотр или список устарел",
        "<p>Обновите список и повторите выбор.</p>",
        StatusCode::CONFLICT,
        &[],
    )
}
