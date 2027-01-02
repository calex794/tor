//! E-11 / S051: every admin read/poll/write revalidates a live account role.
use super::support::{service, status, MessageView, PageQuery, SendForm};
use super::{deny, AuthState};
use crate::auth_cookies::private_response;
use axum::{
    extract::{Form, Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Redirect, Response},
    routing::get,
    Json, Router,
};
use serde::{Deserialize, Serialize};
use tor_accounts::services::security::session_token_digest;
use tor_contracts::auth::SessionActor;
use tor_support::{
    domain::Chat,
    repositories::{attention::InboxPage, postgres::PgSupport},
};

pub(super) fn router() -> Router<AuthState> {
    Router::new()
        .route("/odmen/support", get(index))
        .route("/odmen/support/{id}", get(page))
        .route("/odmen/support/{id}/read", axum::routing::post(mark_read))
        .route("/odmen/support/{id}/close", axum::routing::post(close))
        .route("/odmen/support/{id}/reopen", axum::routing::post(reopen))
        .route("/odmen/support/{id}/messages", get(messages).post(submit))
}

pub(super) async fn administrator(
    state: &AuthState,
    headers: &HeaderMap,
) -> Result<SessionActor, StatusCode> {
    let token = state
        .cookies
        .session_token(headers)
        .ok_or(StatusCode::UNAUTHORIZED)?;
    let actor = state
        .accounts
        .session_actor(&session_token_digest(&token))
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        .ok_or(StatusCode::UNAUTHORIZED)?;
    if !actor.administrator {
        return Err(StatusCode::FORBIDDEN);
    }
    Ok(actor)
}
#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct IndexQuery {
    before: Option<i64>,
    state: Option<String>,
    attention: Option<bool>,
}

pub(super) async fn index(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Query(query): Query<IndexQuery>,
) -> Response {
    if let Err(status) = administrator(&state, &headers).await {
        return denied(status);
    }
    let Some(token) = state.cookies.session_token(&headers) else {
        return denied(StatusCode::UNAUTHORIZED);
    };
    let digest = session_token_digest(&token);
    let store = PgSupport::new(state.accounts.pool().clone());
    if query.attention == Some(true) {
        if query.before.is_some() || query.state.is_some() {
            return denied(StatusCode::BAD_REQUEST);
        }
        let count = match store.admin_attention(&digest).await {
            Ok(count) => count,
            Err(error) => return denied(status(error)),
        };
        return private_response(Json(serde_json::json!({"awaiting_reply": count})), &[]);
    }
    let filter = query.state.as_deref().unwrap_or("all");
    let inbox = match store
        .admin_inbox(&digest, None, query.before, filter, 100)
        .await
    {
        Ok(inbox) => inbox,
        Err(error) => return denied(status(error)),
    };
    let awaiting = inbox.awaiting;
    let (named, waiting) = match named_inbox(&state, inbox).await {
        Ok(rows) => rows,
        Err(status) => return denied(status),
    };
    if let Err(status) = administrator(&state, &headers).await {
        return denied(status);
    }
    super::support::html_response(
        super::support_pages::index(&named, &waiting, awaiting, filter),
        &[],
    )
}

async fn named_inbox(
    state: &AuthState,
    inbox: InboxPage,
) -> Result<(Vec<(Chat, String)>, Vec<i64>), StatusCode> {
    let waiting = inbox
        .rows
        .iter()
        .filter(|row| row.awaiting_reply)
        .map(|row| row.chat.id)
        .collect();
    let chats = inbox.rows.into_iter().map(|row| row.chat).collect();
    Ok((named_chats(state, chats).await?, waiting))
}

async fn named_chats(
    state: &AuthState,
    chats: Vec<Chat>,
) -> Result<Vec<(Chat, String)>, StatusCode> {
    let ids: Vec<_> = chats.iter().filter_map(|chat| chat.requester_id).collect();
    let names: std::collections::HashMap<_, _> = state
        .accounts
        .user_display_names(&ids)
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        .into_iter()
        .collect();
    Ok(chats
        .into_iter()
        .map(|chat| {
            let name = chat
                .requester_id
                .and_then(|id| names.get(&id).cloned())
                .unwrap_or_else(|| chat.guest_alias.clone());
            (chat, name)
        })
        .collect())
}

pub(super) async fn page(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Query(query): Query<PageQuery>,
) -> Response {
    let actor = match administrator(&state, &headers).await {
        Ok(a) => a,
        Err(s) => return denied(s),
    };
    let data = match service(&state)
        .admin_messages(actor, id, query.after_id, query.before_id, 100)
        .await
    {
        Ok(d) => d,
        Err(e) => return denied(status(e)),
    };
    let Some(token) = state.cookies.session_token(&headers) else {
        return denied(StatusCode::UNAUTHORIZED);
    };
    let digest = session_token_digest(&token);
    let store = PgSupport::new(state.accounts.pool().clone());
    let (sidebar, awaiting) = match store.admin_inbox(&digest, None, None, "all", 30).await {
        Ok(inbox) => {
            let awaiting = inbox.awaiting;
            (named_inbox(&state, inbox).await.ok(), Some(awaiting))
        }
        Err(error) => match status(error) {
            StatusCode::UNAUTHORIZED => return denied(StatusCode::UNAUTHORIZED),
            StatusCode::FORBIDDEN => return denied(StatusCode::FORBIDDEN),
            _ => (None, None),
        },
    };
    if let Err(status) = administrator(&state, &headers).await {
        return denied(status);
    }
    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
    super::support::html_response(
        super::support_pages::chat_with_attention(
            &data,
            &csrf,
            true,
            sidebar.as_ref().map(|(rows, _)| rows.as_slice()),
            sidebar.as_ref().map(|(_, waiting)| waiting.as_slice()),
            awaiting,
        ),
        &cookies,
    )
}

pub(super) async fn messages(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Query(query): Query<PageQuery>,
) -> Response {
    let actor = match administrator(&state, &headers).await {
        Ok(a) => a,
        Err(s) => return denied(s),
    };
    let data = match service(&state)
        .admin_messages(actor, id, query.after_id, query.before_id, 100)
        .await
    {
        Ok(d) => d,
        Err(e) => return denied(status(e)),
    };
    #[derive(Serialize)]
    struct Poll {
        ok: bool,
        messages: Vec<MessageView>,
        has_more: bool,
    }
    private_response(
        Json(Poll {
            ok: true,
            messages: data
                .messages
                .into_iter()
                .map(|m| MessageView::new(m, true))
                .collect(),
            has_more: data.has_more,
        })
        .into_response(),
        &[],
    )
}

pub(super) async fn submit(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Form(form): Form<SendForm>,
) -> Response {
    let actor = match administrator(&state, &headers).await {
        Ok(a) => a,
        Err(s) => return denied(s),
    };
    if !state.cookies.same_origin(&headers) || !state.cookies.valid_csrf(&headers, &form.csrf_token)
    {
        return denied(StatusCode::FORBIDDEN);
    }
    let key = headers
        .get("idempotency-key")
        .and_then(|h| h.to_str().ok())
        .or(form.client_message_id.as_deref());
    match service(&state)
        .admin_send(
            actor,
            id,
            &form.body,
            key,
            &tor_accounts::services::security::generate_session_token(),
        )
        .await
    {
        Ok(message)
            if headers
                .get("accept")
                .and_then(|h| h.to_str().ok())
                .is_some_and(|h| h.contains("application/json")) =>
        {
            #[derive(Serialize)]
            struct Receipt {
                ok: bool,
                message: MessageView,
            }
            private_response(
                Json(Receipt {
                    ok: true,
                    message: MessageView::new(message, true),
                })
                .into_response(),
                &[],
            )
        }
        Ok(_) => private_response(Redirect::to(&format!("/odmen/support/{id}")), &[]),
        Err(tor_support::domain::SupportError::Invalid)
            if !headers
                .get("accept")
                .and_then(|h| h.to_str().ok())
                .is_some_and(|h| h.contains("application/json")) =>
        {
            private_response(
                (
                    StatusCode::BAD_REQUEST,
                    super::support_pages::invalid_message(
                        &form.body,
                        &form.csrf_token,
                        &format!("/odmen/support/{id}"),
                    ),
                ),
                &[],
            )
        }
        Err(e) => super::support::json_error(e),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ReadForm {
    csrf_token: String,
    message_id: i64,
}
pub(super) async fn mark_read(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Form(form): Form<ReadForm>,
) -> Response {
    let actor = match administrator(&state, &headers).await {
        Ok(a) => a,
        Err(s) => return denied(s),
    };
    if !state.cookies.same_origin(&headers) || !state.cookies.valid_csrf(&headers, &form.csrf_token)
    {
        return denied(StatusCode::FORBIDDEN);
    }
    match service(&state)
        .admin_mark_read(
            actor,
            id,
            form.message_id,
            &tor_accounts::services::security::generate_session_token(),
        )
        .await
    {
        Ok(()) => private_response(Redirect::to(&format!("/odmen/support/{id}")), &[]),
        Err(e) => denied(status(e)),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct StatusForm {
    csrf_token: String,
    expected_revision: i64,
}

pub(super) async fn close(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Form(form): Form<StatusForm>,
) -> Response {
    let actor = match administrator(&state, &headers).await {
        Ok(a) => a,
        Err(s) => return denied(s),
    };
    if !state.cookies.same_origin(&headers) || !state.cookies.valid_csrf(&headers, &form.csrf_token)
    {
        return denied(StatusCode::FORBIDDEN);
    }
    match service(&state)
        .admin_set_closed(
            actor,
            id,
            true,
            form.expected_revision,
            &tor_accounts::services::security::generate_session_token(),
        )
        .await
    {
        Ok(()) => private_response(Redirect::to(&format!("/odmen/support/{id}")), &[]),
        Err(e) => denied(status(e)),
    }
}

pub(super) async fn reopen(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    Form(form): Form<StatusForm>,
) -> Response {
    let actor = match administrator(&state, &headers).await {
        Ok(a) => a,
        Err(s) => return denied(s),
    };
    if !state.cookies.same_origin(&headers) || !state.cookies.valid_csrf(&headers, &form.csrf_token)
    {
        return denied(StatusCode::FORBIDDEN);
    }
    match service(&state)
        .admin_set_closed(
            actor,
            id,
            false,
            form.expected_revision,
            &tor_accounts::services::security::generate_session_token(),
        )
        .await
    {
        Ok(()) => private_response(Redirect::to(&format!("/odmen/support/{id}")), &[]),
        Err(e) => denied(status(e)),
    }
}

fn denied(status: StatusCode) -> Response {
    tracing::warn!(
        status = status.as_u16(),
        request_id = tor_accounts::services::security::generate_session_token(),
        "support administrative request refused"
    );
    deny(status)
}
