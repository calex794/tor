//! TEAM-05C: session-scoped, server-paged native dialog and atomic save.
use super::{session_failure, team_error, TeamState};
use crate::{
    auth_cookies::private_response,
    pages::{book_card_parts::mini_cover, escape_html},
};
use axum::{
    extract::{Form, Path, State},
    http::{HeaderMap, StatusCode},
    response::{Redirect, Response},
};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fmt::Write,
};
use tor_accounts::services::security::session_token_digest;
use tor_books::{
    repositories::{
        cover_slots::PgCoverSlots,
        translation_teams::{PgTranslationTeams, VisibleTeamAddress},
    },
    services::translation_teams::{TeamAssignmentService, TeamBookChoice, TeamBookEdit, TeamError},
};

const PAGE_SIZE: usize = 24;
const MAX_ROWS: usize = 40;

pub(super) async fn load(
    state: &TeamState,
    actor: i64,
    digest: &[u8; 32],
    address: &VisibleTeamAddress,
    search: &str,
    before: Option<i64>,
    csrf: &str,
) -> Result<String, TeamError> {
    let rows = TeamAssignmentService::new(state.books.clone())
        .owned_picker(
            actor,
            digest,
            address.team_id,
            search,
            before,
            PAGE_SIZE as i64 + 1,
        )
        .await?;
    let ids: Vec<u64> = rows
        .iter()
        .take(PAGE_SIZE)
        .filter_map(|row| u64::try_from(row.id).ok())
        .collect();
    let covers = PgCoverSlots::new(state.accounts.pool().clone())
        .public_card_ids(&ids)
        .await
        .unwrap_or_default();
    Ok(render(address, &rows, &covers, search, before, csrf))
}

fn render(
    address: &VisibleTeamAddress,
    rows: &[TeamBookChoice],
    covers: &HashSet<u64>,
    search: &str,
    before: Option<i64>,
    csrf: &str,
) -> String {
    let team = address.team_id;
    let slug = escape_html(&address.canonical_slug);
    let search = escape_html(search);
    let csrf = escape_html(csrf);
    let mut html = format!(
        r#"<dialog open class="team-book-picker" data-team-book-picker aria-labelledby="team-book-picker-title">
<header class="team-book-picker__header"><h2 id="team-book-picker-title">Выбрать свои книги</h2><a class="ui-button ui-button--ghost" data-picker-close href="/teams/{slug}">Закрыть</a></header>
<p>Отметьте книги для этой команды. Книги другой команды здесь нельзя перенести. Сохраните изменения этой страницы перед новым поиском или переходом.</p>
<form method="get" action="/teams/{slug}" class="team-book-picker__search">
<input type="hidden" name="pick" value="true">
<label>Название или ID<input class="ui-input" name="pick_search" maxlength="200" value="{search}"></label>
<button class="ui-button" type="submit">Найти</button></form>
<form method="post" action="/me/teams/{team}/books/selection" class="team-book-picker__selection">
<input type="hidden" name="csrf_token" value="{csrf}">
<div class="team-book-picker__list">"#
    );
    let mut editable = false;
    for row in rows.iter().take(PAGE_SIZE) {
        let id = row.id;
        let cover = mini_cover(id, u64::try_from(id).is_ok_and(|id| covers.contains(&id)));
        let selected = row.current_team_id == Some(team);
        let other = row.current_team_id.is_some() && !selected;
        let label = if other {
            format!(
                "Другая команда: {}",
                escape_html(row.current_team_name.as_deref().unwrap_or("Недоступна"))
            )
        } else if selected {
            "В этой команде".into()
        } else {
            "Без команды".into()
        };
        let title = escape_html(&row.title);
        write!(
            html,
            r#"<div class="team-book-picker__row">{cover}<label class="team-book-picker__book" for="team-pick-{id}"><strong>{title}</strong><small>№{id} · {label}</small></label>"#
        )
        .expect("String");
        if other {
            write!(
                html,
                r#"<input id="team-pick-{id}" type="checkbox" disabled aria-label="Недоступно">"#
            )
            .expect("String");
        } else {
            editable = true;
            let old = if selected { 1 } else { 0 };
            let checked = if selected { " checked" } else { "" };
            write!(
                html,
                r#"<input type="hidden" name="shown" value="{id}:{old}">
<input id="team-pick-{id}" type="checkbox" name="selected" value="{id}"{checked} aria-label="Выбрать: {title}">"#
            )
            .expect("String");
        }
        html.push_str("</div>");
    }
    if rows.is_empty() {
        html.push_str("<p>Нет собственных книг по этому запросу.</p>");
    }
    html.push_str("</div>");
    if editable {
        html.push_str(
            r#"<div class="ui-form-actions"><button class="ui-button" type="submit">Сохранить</button><button class="ui-button ui-button--ghost" type="reset">Отменить изменения</button></div>"#,
        );
    }
    html.push_str("</form>");
    if before.is_some() || rows.len() > PAGE_SIZE {
        write!(
            html,
            r#"<form method="get" action="/teams/{slug}" class="team-storefront__pager">
<input type="hidden" name="pick" value="true"><input type="hidden" name="pick_search" value="{search}">"#
        )
        .expect("String");
        if before.is_some() {
            html.push_str(
                r#"<button class="ui-button ui-button--ghost" type="submit">К началу</button>"#,
            );
        }
        if rows.len() > PAGE_SIZE {
            write!(
                html,
                r#"<button class="ui-button ui-button--ghost" type="submit" name="pick_before" value="{}">Дальше</button>"#,
                rows[PAGE_SIZE - 1].id
            )
            .expect("String");
        }
        html.push_str("</form>");
    }
    html.push_str("</dialog>");
    html
}

fn positive(value: &str) -> Result<i64, TeamError> {
    value
        .parse::<i64>()
        .ok()
        .filter(|id| *id > 0)
        .ok_or(TeamError::Invalid)
}

/// Repeated native checkbox fields, no client-side JSON or replacement
/// of the complete membership set. Reject duplicates and unknown names.
fn parse(fields: Vec<(String, String)>) -> Result<(String, Vec<TeamBookEdit>), TeamError> {
    if fields.len() > 2 * MAX_ROWS + 1 {
        return Err(TeamError::Invalid);
    }
    let mut csrf = None;
    let mut shown = BTreeMap::new();
    let mut selected = BTreeSet::new();
    for (name, value) in fields {
        match name.as_str() {
            "csrf_token" if csrf.is_none() && value.len() <= 128 => csrf = Some(value),
            "shown" => {
                let (id, was) = value.split_once(':').ok_or(TeamError::Invalid)?;
                let was = match was {
                    "0" => false,
                    "1" => true,
                    _ => return Err(TeamError::Invalid),
                };
                if shown.insert(positive(id)?, was).is_some() {
                    return Err(TeamError::Invalid);
                }
            }
            "selected" => {
                if !selected.insert(positive(&value)?) {
                    return Err(TeamError::Invalid);
                }
            }
            _ => return Err(TeamError::Invalid),
        }
    }
    if shown.len() > MAX_ROWS || selected.iter().any(|id| !shown.contains_key(id)) {
        return Err(TeamError::Invalid);
    }
    let edits = shown
        .into_iter()
        .filter_map(|(book_id, was_selected)| {
            let selected = selected.contains(&book_id);
            (was_selected != selected).then_some(TeamBookEdit {
                book_id,
                was_selected,
                selected,
            })
        })
        .collect();
    Ok((csrf.ok_or(TeamError::Invalid)?, edits))
}

pub(super) async fn save(
    State(state): State<TeamState>,
    Path(team_id): Path<i64>,
    headers: HeaderMap,
    Form(fields): Form<Vec<(String, String)>>,
) -> Response {
    if !state.cookies.same_origin(&headers) {
        return private_response(StatusCode::FORBIDDEN, &[]);
    }
    let (csrf, edits) = match parse(fields) {
        Ok(value) => value,
        Err(error) => return team_error(error),
    };
    if !state.cookies.valid_csrf(&headers, &csrf) {
        return private_response(StatusCode::FORBIDDEN, &[]);
    }
    let Some(token) = state.cookies.session_token(&headers) else {
        return session_failure(StatusCode::UNAUTHORIZED);
    };
    let digest = session_token_digest(&token);
    let actor = match state.accounts.active_session_user(&digest).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return session_failure(StatusCode::UNAUTHORIZED),
        Err(_) => return session_failure(StatusCode::SERVICE_UNAVAILABLE),
    };
    match TeamAssignmentService::new(state.books.clone())
        .save_owned_picker(actor, &digest, team_id, &edits)
        .await
    {
        Ok(()) => {
            let destination = match PgTranslationTeams::new(state.accounts.pool().clone())
                .current_slug(actor, team_id)
                .await
            {
                Ok(slug) => format!("/teams/{slug}"),
                Err(_) => format!("/me/teams/{team_id}/books"),
            };
            private_response(Redirect::to(&destination), &[])
        }
        Err(TeamError::Conflict) => private_response(
            (
                StatusCode::CONFLICT,
                "Связь одной из книг изменилась. Ничего не сохранено; откройте выбор книг заново.",
            ),
            &[],
        ),
        Err(error) => team_error(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_changed_displayed_rows_are_submitted() {
        let fields = |pairs: &[(&str, &str)]| {
            pairs
                .iter()
                .map(|(key, value)| (key.to_string(), value.to_string()))
                .collect()
        };
        let (_, edits) = parse(fields(&[
            ("csrf_token", "token"),
            ("shown", "3:1"),
            ("shown", "4:0"),
            ("shown", "5:1"),
            ("selected", "4"),
            ("selected", "5"),
        ]))
        .unwrap();
        assert_eq!(
            edits,
            vec![
                TeamBookEdit {
                    book_id: 3,
                    was_selected: true,
                    selected: false,
                },
                TeamBookEdit {
                    book_id: 4,
                    was_selected: false,
                    selected: true,
                },
            ]
        );
        assert_eq!(
            parse(fields(&[("csrf_token", "token"), ("selected", "9")])),
            Err(TeamError::Invalid)
        );
        assert_eq!(
            parse(fields(&[
                ("csrf_token", "token"),
                ("shown", "3:0"),
                ("shown", "3:1"),
            ])),
            Err(TeamError::Invalid)
        );
    }
}
