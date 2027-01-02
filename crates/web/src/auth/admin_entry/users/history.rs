//! Display only recorded account changes, never infer past events from current state.
use super::registry::Lookup;
use crate::{auth::AuthState, pages};
use axum::http::StatusCode;
use std::fmt::Write as _;
use tor_accounts::repositories::{
    admin_account_history::AccountHistoryEvent,
    admin_users::AdminUsersError,
};

fn operation(event: &AccountHistoryEvent) -> String {
    match (event.operation.as_str(), event.value.as_str()) {
        ("book_creation", "granted") => "Создание книг разрешено".into(),
        ("book_creation", "revoked") => "Создание книг запрещено".into(),
        ("administrator", "granted") => "Назначена роль администратора".into(),
        ("administrator", "revoked") => "Снята роль администратора".into(),
        ("moderator", "granted") => "Назначена роль модератора".into(),
        ("moderator", "revoked") => "Снята роль модератора".into(),
        ("author", "granted") => "Назначена роль автора".into(),
        ("author", "revoked") => "Снята роль автора".into(),
        ("state", "active") => "Аккаунт активирован".into(),
        ("state", "suspended") => "Аккаунт ограничен".into(),
        ("state", "closed") => "Аккаунт закрыт".into(),
        ("session_revocation", "single") => "Завершён сеанс".into(),
        ("session_revocation", "all") => "Завершены сеансы".into(),
        _ => format!(
            "Записано: {} — {}",
            pages::escape_html(&event.operation),
            pages::escape_html(&event.value),
        ),
    }
}

pub(super) async fn render(
    state: &AuthState,
    digest: &[u8; 32],
    query: &Lookup,
    target: i64,
) -> Result<String, StatusCode> {
    let before = query.history_cursor()?;
    let page = state
        .accounts
        .administrator_account_history(digest, target, before)
        .await
        .map_err(|error| match error {
            AdminUsersError::Invalid => StatusCode::BAD_REQUEST,
            AdminUsersError::Denied => StatusCode::FORBIDDEN,
            AdminUsersError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
        })?;
    let mut body = String::from(
        r#"<section class="admin-user-history"><h2>История аккаунта</h2><p>Изменения ролей, разрешения создания книг и административный отзыв сеансов.</p>"#,
    );
    if page.rows.is_empty() {
        body.push_str("<p>Записей на этой странице нет.</p>");
    } else {
        body.push_str(r#"<div class="admin-users-table-wrap" tabindex="0" role="region" aria-label="История аккаунта"><table class="admin-users-table"><thead><tr><th scope="col">Время (МСК)</th><th scope="col">Действие</th><th scope="col">Администратор</th><th scope="col">Количество сеансов</th></tr></thead><tbody>"#);
        for event in &page.rows {
            let actor = pages::admin_shell::queue_card::identity_link(
                Some(event.actor_id),
                Some((event.actor_exists, event.actor_name.as_deref())),
            );
            let affected = event.affected.map_or_else(|| "—".into(), |n| n.to_string());
            write!(
                body,
                r#"<tr data-account-event="{}-{}"><td>{}</td><td>{}</td><td>{actor}</td><td>{affected}</td></tr>"#,
                event.kind, event.id, pages::escape_html(&event.time_msk), operation(event),
            )
            .expect("String");
        }
        body.push_str("</tbody></table></div>");
    }
    if let Some(cursor) = page.next {
        let path = pages::escape_html(&format!(
            "{}&history_before={}.{}.{}",
            query.path(Some((target, "history"))),
            cursor.micros, cursor.kind, cursor.id,
        ));
        write!(
            body,
            r#"<p><a class="ui-button ui-button--ghost" href="{path}">Предыдущие события</a></p>"#
        )
        .expect("String");
    }
    body.push_str("</section>");
    Ok(body)
}
