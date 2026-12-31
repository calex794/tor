//! TEAM-07C: native recipient inbox; existing recipient decision routes.
use super::TeamState;
use crate::pages::escape_html;
use axum::http::HeaderMap;
use std::fmt::Write;
use tor_accounts::services::security::session_token_digest;
use tor_books::{
    repositories::translation_team_invites::InboxInvite, services::translation_teams::TeamError,
};

const PAGE_SIZE: usize = 49;

pub(super) async fn panel(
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
    let rows = state
        .invites
        .incoming_invites(actor, &digest, before)
        .await?;
    Ok(render(&rows, before, csrf))
}

fn render(rows: &[InboxInvite], before: Option<i64>, csrf: &str) -> String {
    let mut html = String::from(
        r#"<section id="team-invites" class="me-section"><h2>Входящие приглашения</h2>"#,
    );
    if rows.is_empty() {
        html.push_str("<p>Нет ожидающих приглашений.</p>");
    }
    html.push_str(r#"<ul class="team-roster__list">"#);
    for row in rows.iter().take(PAGE_SIZE) {
        let reference = escape_html(&row.reference);
        let csrf = escape_html(csrf);
        write!(
            html,
            r#"<li><strong>{}</strong><div class="team-roster__actions">
<form method="post" action="/me/teams/invites/{reference}/accept">
<input type="hidden" name="csrf_token" value="{csrf}">
<button class="ui-button" type="submit">Принять</button></form>
<form method="post" action="/me/teams/invites/{reference}/decline">
<input type="hidden" name="csrf_token" value="{csrf}">
<button class="ui-button ui-button--ghost" type="submit">Отклонить</button></form>
</div></li>"#,
            escape_html(&row.team_name)
        )
        .expect("String formatting");
    }
    html.push_str("</ul>");
    if before.is_some() {
        html.push_str(r##"<a class="ui-button ui-button--ghost" href="/me/teams#team-invites">К началу приглашений</a>"##);
    }
    if rows.len() > PAGE_SIZE {
        write!(
            html,
            r##"<a class="ui-button ui-button--ghost" href="/me/teams?invite_before={}#team-invites">Следующие приглашения</a>"##,
            rows[PAGE_SIZE - 1].team_id
        )
        .expect("String formatting");
    }
    html.push_str("</section>");
    html
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inbox_escapes_names_and_uses_native_recipient_actions() {
        let rows = [InboxInvite {
            team_id: 1,
            team_name: "<script>".to_owned(),
            reference: format!("inbox-1-{}", "a".repeat(64)),
        }];
        let html = render(&rows, None, "csrf");
        assert!(html.contains("&lt;script&gt;"));
        assert!(!html.contains("<script>"));
        assert!(html.contains("/accept"));
        assert!(html.contains("/decline"));
        assert!(html.contains("name=\"csrf_token\""));
    }
}
