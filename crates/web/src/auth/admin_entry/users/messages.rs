//! Audited read-only direct mailbox within an exact account card.
use super::registry::Lookup;
use crate::{auth::AuthState, pages::escape_html};
use axum::http::StatusCode;
use std::fmt::Write as _;
use tor_social::repositories::admin_mail::PgAdminMail;

pub(super) async fn render(
    state: &AuthState,
    digest: &[u8; 32],
    query: &Lookup,
    target: i64,
) -> Result<String, StatusCode> {
    let (conversation, mail_before, message_before) = query.mail_selection();
    let store = PgAdminMail::new(state.accounts.pool().clone());
    let mut body = String::from(
        r#"<section class="admin-user-mail"><h2>Личные сообщения</h2><p>Только просмотр. Доступ регистрируется в журнале аудита.</p>"#,
    );
    if let Some(id) = conversation {
        let rows = store
            .account_messages(digest, target, id, message_before, 50)
            .await
            .map_err(crate::auth::mail::status)?;
        let back = escape_html(&query.mail_path(target, None, mail_before, None));
        write!(
            body,
            r#"<p><a href="{back}">К диалогам пользователя</a></p><h3>Диалог #{id}</h3>"#
        )
        .expect("String");
        if rows.is_empty() {
            body.push_str("<p>Сообщений нет.</p>");
        }
        for row in &rows {
            let sender = escape_html(&row.sender_name);
            let sender_path = escape_html(&query.path(Some((row.sender_id, "main"))));
            let message = escape_html(&row.body);
            write!(
                body,
                r#"<article class="admin-record" data-message-id="{}"><strong><a href="{sender_path}">{sender} (#{})</a></strong><p class="mail-message-body">{message}</p></article>"#,
                row.id, row.sender_id,
            )
            .expect("String");
        }
        if rows.len() == 50
            && let Some(first) = rows.first()
        {
            let older =
                escape_html(&query.mail_path(target, Some(id), mail_before, Some(first.id)));
            write!(
                body,
                r#"<a class="ui-button ui-button--ghost" href="{older}">Предыдущие сообщения</a>"#
            )
            .expect("String");
        }
    } else {
        let rows = store
            .mailbox(digest, target, mail_before, 50)
            .await
            .map_err(crate::auth::mail::status)?;
        if rows.is_empty() {
            body.push_str("<p>Переписок нет.</p>");
        } else {
            body.push_str(r#"<div class="admin-users-table-wrap" tabindex="0" role="region" aria-label="Личные диалоги"><table class="admin-users-table"><thead><tr><th>Собеседник</th><th>Сообщений</th><th>Диалог</th></tr></thead><tbody>"#);
            for row in &rows {
                let peer = if row.user_low == target {
                    row.user_high
                } else {
                    row.user_low
                };
                let name = escape_html(row.peer_name.as_deref().unwrap_or("Пользователь"));
                let peer_path = escape_html(&query.path(Some((peer, "main"))));
                let dialog_path =
                    escape_html(&query.mail_path(target, Some(row.id), mail_before, None));
                write!(
                    body,
                    r#"<tr data-conversation-id="{}"><td><a href="{peer_path}">{name} (#{peer})</a></td><td>{}</td><td><a href="{dialog_path}">Открыть диалог #{}</a></td></tr>"#,
                    row.id, row.message_count, row.id,
                )
                .expect("String");
            }
            body.push_str("</tbody></table></div>");
        }
        if rows.len() == 50
            && let Some(last) = rows.last()
        {
            let older = escape_html(&query.mail_path(target, None, Some(last.id), None));
            write!(
                body,
                r#"<a class="ui-button ui-button--ghost" href="{older}">Предыдущие диалоги</a>"#
            )
            .expect("String");
        }
    }
    body.push_str("</section>");
    Ok(body)
}
