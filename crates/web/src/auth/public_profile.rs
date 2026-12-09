//! Public source-profile entry for direct mail and friendship; account lookup stays in tor-accounts.
use super::{deny, session_user, AuthState};
use crate::{auth_cookies::private_response, pages};
use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    response::Response,
};
use std::fmt::Write as _;

pub(super) async fn page(
    State(state): State<AuthState>,
    Path(display_name): Path<String>,
    headers: HeaderMap,
) -> Response {
    let normalized = display_name.trim();
    if normalized.is_empty() || normalized.chars().count() > 80 {
        return deny(StatusCode::NOT_FOUND);
    }
    let (recipient, name) = match state
        .accounts
        .public_profile_by_display_name(normalized)
        .await
    {
        Ok(Some(row)) => row,
        Ok(None) => return deny(StatusCode::NOT_FOUND),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    render_profile(state, headers, recipient, name, None).await
}

pub(super) async fn by_handle(
    State(state): State<AuthState>,
    Path(handle): Path<String>,
    headers: HeaderMap,
) -> Response {
    let (recipient, name, canonical_handle) =
        match state.accounts.public_profile_by_handle(&handle).await {
            Ok(Some(row)) => row,
            Ok(None) => return deny(StatusCode::NOT_FOUND),
            Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
        };
    render_profile(state, headers, recipient, name, Some(canonical_handle)).await
}

async fn render_profile(
    state: AuthState,
    headers: HeaderMap,
    recipient: i64,
    name: String,
    handle: Option<String>,
) -> Response {
    let visitor = match session_user(&state, &headers).await {
        Ok(value) => value,
        Err(status) => return deny(status),
    };
    let mut action = String::new();
    let mut cookies = Vec::new();
    if let Some(actor) = visitor.filter(|id| *id != recipient) {
        use tor_social::repositories::friendships::{FriendState, PgFriendships};
        let state_view = match PgFriendships::new(state.accounts.pool().clone())
            .state(actor, recipient)
            .await
        {
            Ok(value) => value,
            Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
        };
        let (token, issued_cookies) = state.cookies.csrf_for_page(&headers);
        cookies = issued_cookies;
        let token = pages::escape_html(&token);
        let following = match state.creator_follows.is_following(actor, recipient).await {
            Ok(value) => value,
            Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
        };
        let (suffix, label) = if following {
            ("unsubscribe", "Отписаться")
        } else {
            ("subscribe", "Подписаться")
        };
        // This action targets the active account, independently of Book discovery
        // and without conferring a chapter purchase or age entitlement.
        write!(
            action,
            "<form method=\"post\" action=\"/users/{recipient}/{suffix}\"><input type=\"hidden\" name=\"csrf_token\" value=\"{token}\"><button type=\"submit\">{label}</button></form>"
        )
        .expect("String");
        // The source shows mail on logged-in, non-self profiles.
        // The server's block/send guard remains authoritative after a click.
        write!(
            action,
            "<form method=\"post\" action=\"/mail/start/{recipient}\"><input type=\"hidden\" name=\"csrf_token\" value=\"{token}\"><button type=\"submit\" class=\"ui-button ui-button--ghost\">Почта</button></form>"
        )
        .expect("String");
        let friend_action = match state_view {
            FriendState::None => Some(("friend", "Добавить в друзья")),
            FriendState::Incoming => Some(("friend", "Принять в друзья")),
            FriendState::Friends => Some(("unfriend", "Удалить из друзей")),
            FriendState::Outgoing => Some(("unfriend", "Отменить заявку")),
            _ => None,
        };
        if let Some((suffix, label)) = friend_action {
            write!(
                action,
                "<form method=\"post\" action=\"/users/{recipient}/{suffix}\"><input type=\"hidden\" name=\"csrf_token\" value=\"{token}\"><button type=\"submit\">{label}</button></form>"
            )
            .expect("String");
        } else {
            action.push_str("<p>Действие недоступно: переписка заблокирована.</p>");
        }
        if state_view == FriendState::Outgoing {
            action.push_str("<p>Заявка уже отправлена.</p>");
        }
        if state_view == FriendState::Incoming {
            write!(
                action,
                "<form method=\"post\" action=\"/users/{recipient}/unfriend\"><input type=\"hidden\" name=\"csrf_token\" value=\"{token}\"><button type=\"submit\">Отклонить заявку</button></form>"
            )
            .expect("String");
        }
        if !matches!(
            state_view,
            FriendState::BlockedByMe | FriendState::BlockedMe
        ) {
            write!(
                action,
                "<form method=\"post\" action=\"/users/{recipient}/block\"><input type=\"hidden\" name=\"csrf_token\" value=\"{token}\"><button type=\"submit\">Заблокировать</button></form>"
            )
            .expect("String");
        }
    }
    let handle_label = handle.map_or_else(String::new, |handle| {
        format!("<p>@{}</p>", pages::escape_html(&handle))
    });
    let html = pages::layout(
        "Публичный профиль",
        "Профиль участника.",
        &format!(
        "<section class=\"me-page\"><div class=\"container\"><h1>{}</h1>{handle_label}{action}</div></section>",
        pages::escape_html(&name)
    ),
    );
    private_response(html, &cookies)
}
