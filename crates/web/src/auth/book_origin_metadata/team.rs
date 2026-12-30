//! TEAM-05B: Book owner selection in the existing properties tab.
use super::AuthState;
use crate::pages::escape_html;
use axum::http::StatusCode;
use std::fmt::Write;
use tor_books::{
    repositories::translation_team_books::PgTeamBooks,
    services::translation_teams::{OwnedBookTeamOptions, TeamAssignmentService, TeamError},
};

pub(super) async fn load(
    state: &AuthState,
    actor: i64,
    digest: &[u8; 32],
    id: i64,
    owner: bool,
    csrf: &str,
) -> Result<String, StatusCode> {
    if !owner {
        return Ok(String::new());
    }
    let service = TeamAssignmentService::new(PgTeamBooks::new(state.accounts.pool().clone()));
    match service.owned_team_options(actor, digest, id).await {
        Ok(options) => Ok(render(id, &options, csrf)),
        Err(TeamError::Missing) => Ok("<p>Изменение команды недоступно.</p>".into()),
        Err(_) => Err(StatusCode::SERVICE_UNAVAILABLE),
    }
}

fn render(book: i64, options: &OwnedBookTeamOptions, csrf: &str) -> String {
    let current = options.current_team_id.unwrap_or(0);
    let csrf = escape_html(csrf);
    let no_team = if current == 0 { " checked" } else { "" };
    let mut html = format!(
        r#"<form class="auth-form" data-property-save-form method="post" action="/me/books/{book}/settings/team">
<input type="hidden" name="csrf_token" value="{csrf}">
<input type="hidden" name="expected_team_id" value="{current}">
<fieldset><legend>Команда книги</legend>
<p>Книга может принадлежать только одной команде. Это не меняет владельца, права доступа и доходы.</p>
<label><input type="radio" name="target_team_id" value="0"{no_team} required> Без команды</label>"#
    );
    for team in &options.teams {
        let checked = if team.id == current { " checked" } else { "" };
        let disabled = if team.eligible { "" } else { " disabled" };
        let hint = if team.eligible {
            ""
        } else {
            " (недоступна)"
        };
        write!(
            html,
            r#"<label><input type="radio" name="target_team_id" value="{}"{checked}{disabled} required> {}{hint}</label>"#,
            team.id,
            escape_html(&team.name)
        )
        .expect("String");
    }
    html.push_str("</fieldset>");
    if current != 0
        && options
            .teams
            .iter()
            .any(|team| team.eligible && team.id != current)
    {
        html.push_str(
            r#"<label><input type="checkbox" name="confirm_transfer" value="true"> Подтверждаю перенос книги в другую команду. При выборе «Без команды» подтверждение не требуется.</label>"#,
        );
    }
    html.push_str(
        r#"<div class="ui-form-actions"><button class="ui-button" type="submit" data-property-save>Сохранить</button>
<button class="ui-button ui-button--ghost" type="reset">Отменить изменения</button></div></form>"#,
    );
    html
}

#[cfg(test)]
mod tests {
    use super::*;
    use tor_books::repositories::translation_team_books::TeamBookTeamOption;

    #[test]
    fn radio_is_single_choice_and_transfer_is_explicit() {
        let html = render(
            7,
            &OwnedBookTeamOptions {
                current_team_id: Some(3),
                teams: vec![
                    TeamBookTeamOption {
                        id: 3,
                        name: "<current>".into(),
                        eligible: true,
                    },
                    TeamBookTeamOption {
                        id: 4,
                        name: "Other".into(),
                        eligible: true,
                    },
                ],
            },
            "a&b",
        );
        assert!(html.contains(r#"action="/me/books/7/settings/team""#));
        assert!(html.contains(r#"name="expected_team_id" value="3""#));
        assert!(html.contains(r#"name="target_team_id" value="3" checked"#));
        assert_eq!(html.matches(" checked").count(), 1);
        assert!(html.contains(r#"name="confirm_transfer" value="true""#));
        assert!(html.contains("&lt;current&gt;"));
        assert!(html.contains("a&amp;b"));
        let none = render(
            7,
            &OwnedBookTeamOptions {
                current_team_id: None,
                teams: vec![],
            },
            "csrf",
        );
        assert!(none.contains(r#"name="target_team_id" value="0" checked"#));
        assert!(!none.contains("confirm_transfer"));
    }
}
