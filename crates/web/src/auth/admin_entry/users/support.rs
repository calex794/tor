//! One account's support conversation, not private mail or a second support system.
use crate::{auth::AuthState, pages::escape_html};
use axum::http::StatusCode;
use std::fmt::Write as _;
use std::time::Duration;
use tor_support::repositories::postgres::PgSupport;

pub(super) async fn attention(state: &AuthState, digest: &[u8; 32]) -> Option<i64> {
    let store = PgSupport::new(state.accounts.pool().clone());
    tokio::time::timeout(Duration::from_millis(250), store.admin_attention(digest))
        .await
        .ok()
        .and_then(Result::ok)
}

pub(super) async fn account_inbox(
    state: &AuthState,
    digest: &[u8; 32],
    target: i64,
) -> Result<(String, i64), StatusCode> {
    let store = PgSupport::new(state.accounts.pool().clone());
    let inbox = store
        .admin_inbox(digest, Some(target), None, "all", 20)
        .await
        .map_err(|error| match error {
            tor_support::domain::SupportError::Invalid => StatusCode::BAD_REQUEST,
            tor_support::domain::SupportError::NotFound => StatusCode::NOT_FOUND,
            tor_support::domain::SupportError::Denied => StatusCode::FORBIDDEN,
            tor_support::domain::SupportError::Conflict => StatusCode::CONFLICT,
            tor_support::domain::SupportError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
        })?;
    let mut content = String::from(r#"<section class="admin-user-support"><h2>Поддержка</h2>"#);
    if inbox.rows.is_empty() {
        content.push_str("<p>Обращений нет.</p>");
    }
    for row in inbox.rows {
        if row.chat.requester_id != Some(target) {
            return Err(StatusCode::SERVICE_UNAVAILABLE);
        }
        let status = if row.chat.is_closed {
            "Закрыто"
        } else if row.awaiting_reply {
            "Ожидает ответа"
        } else {
            "Ответ отправлен"
        };
        let id = row.chat.id;
        let preview = escape_html(&row.chat.last_message_preview);
        write!(
            content,
            r#"<article class="admin-record" data-support-conversation="{id}"><h3>Обращение #{id}</h3><p>{status}</p><p>{preview}</p><a class="ui-button ui-button--ghost" href="/odmen/support/{id}">Открыть обращение</a></article>"#
        )
        .expect("String");
    }
    content.push_str("</section>");
    Ok((content, inbox.awaiting))
}
