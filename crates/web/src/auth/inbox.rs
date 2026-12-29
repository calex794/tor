//! E-03: private Inbox browser and JSON access to canonical received replies.
use super::{deny, session_user, AuthState};
use crate::{auth_cookies::private_response, pages};
use axum::{
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Redirect, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;
use tor_discussions::{
    repositories::{inbox::PgInbox, public_book_comments::ListCommentsError},
    services::inbox::{comment_url, InboxFilter, InboxPage, InboxService},
};

#[derive(Default, Deserialize)]
pub(super) struct InboxQuery {
    filter: Option<String>,
    after: Option<i64>,
    limit: Option<u16>,
}

async fn load(state: &AuthState, actor: i64, query: InboxQuery) -> Result<InboxPage, StatusCode> {
    let filter =
        InboxFilter::parse(query.filter.as_deref()).map_err(|_| StatusCode::BAD_REQUEST)?;
    InboxService::new(PgInbox::new(state.accounts.pool().clone()))
        .list(actor, filter, query.after, query.limit.unwrap_or(25))
        .await
        .map_err(|err| match err {
            ListCommentsError::Invalid => StatusCode::BAD_REQUEST,
            ListCommentsError::Unavailable => StatusCode::SERVICE_UNAVAILABLE,
        })
}

pub(super) async fn page(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Query(query): Query<InboxQuery>,
) -> Response {
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return private_response(Redirect::to("/login"), &[]),
        Err(status) => return deny(status),
    };
    let page = match load(&state, actor, query).await {
        Ok(page) => page,
        Err(status) => return deny(status),
    };
    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
    private_response(render(&page, &csrf), &cookies)
}

#[derive(Serialize)]
struct ApiItem {
    id: String,
    kind: &'static str,
    created_at: String,
    book_id: String,
    book_title: String,
    url: String,
    is_read: bool,
}
#[derive(Serialize)]
struct ApiPage {
    items: Vec<ApiItem>,
    next_cursor: Option<String>,
}

pub(super) async fn api(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Query(query): Query<InboxQuery>,
) -> Response {
    let actor = match session_user(&state, &headers).await {
        Ok(Some(actor)) => actor,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(status) => return deny(status),
    };
    let page = match load(&state, actor, query).await {
        Ok(page) => page,
        Err(status) => return deny(status),
    };
    let response = ApiPage {
        items: page
            .items
            .iter()
            .map(|item| ApiItem {
                id: item.reply.comment_id.to_string(),
                kind: if item.is_mention { "mention" } else { "reply" },
                created_at: item.created_at.clone(),
                book_id: item.reply.book_id.to_string(),
                book_title: item.reply.book_title.clone(),
                url: comment_url(item.reply.book_id, item.reply.comment_id),
                is_read: item.reply.is_read,
            })
            .collect(),
        next_cursor: page.next_after.map(|n| n.to_string()),
    };
    private_response(Json(response).into_response(), &[])
}

fn render(page: &InboxPage, csrf: &str) -> axum::response::Html<String> {
    let mut cards = String::new();
    use tor_accounts::services::security::generate_session_token;
    for item in &page.items {
        let r = &item.reply;
        let url = comment_url(r.book_id, r.comment_id);
        let label = if r.is_read {
            "Прочитано"
        } else {
            "Не прочитано"
        };
        let state_class = if r.is_read { " is-read" } else { " is-unread" };
        let next = if r.is_read { "unread" } else { "read" };
        let button = if r.is_read {
            "Отметить непрочитанным"
        } else {
            "Отметить прочитанным"
        };
        let heading = if item.is_mention {
            "Вас упомянули"
        } else {
            "Ответ в книге"
        };
        write!(
            cards,
            "<article class=\"me-now-card inbox-card{state_class}\"><div class=\"inbox-card__heading\"><span class=\"notification-card__status\">{label}</span><a class=\"inbox-card__link\" href=\"{}\"><strong>{heading} «{}»</strong></a></div><form class=\"inbox-card__state\" method=\"post\" action=\"/me/replies/{}/read-state\"><input type=\"hidden\" name=\"csrf_token\" value=\"{}\"><input type=\"hidden\" name=\"state\" value=\"{next}\"><input type=\"hidden\" name=\"return_to\" value=\"inbox\"><button class=\"ui-button ui-button--ghost ui-button--small\" type=\"submit\">{button}</button></form>",
            pages::escape_html(&url), pages::escape_html(&r.book_title),
            r.comment_id, pages::escape_html(csrf),
        )
        .expect("String");
        let command_key = generate_session_token();
        write!(
            cards,
            "<details class=\"comment-reply\"><summary>Ответить на сообщение №{}</summary><form method=\"post\" action=\"/books/{}/comments\" class=\"comments-form\"><label for=\"inbox-reply-{}\">Ваш ответ</label><textarea id=\"inbox-reply-{}\" class=\"ui-textarea comments-form__input\" name=\"body\" rows=\"3\" maxlength=\"2000\" required></textarea><input type=\"hidden\" name=\"parent_id\" value=\"{}\"><input type=\"hidden\" name=\"command_key\" value=\"{}\"><input type=\"hidden\" name=\"csrf_token\" value=\"{}\"><input type=\"hidden\" name=\"return_to\" value=\"inbox\"><button class=\"ui-button ui-button--primary\" type=\"submit\">Отправить ответ</button></form></details></article>",
            r.comment_id, r.book_id, r.comment_id, r.comment_id, r.comment_id,
            command_key, pages::escape_html(csrf),
        )
        .expect("String");
    }
    if cards.is_empty() {
        let message = match page.filter {
            InboxFilter::All => "Ответов пока нет.",
            InboxFilter::Unread => "Непрочитанных ответов нет.",
            InboxFilter::Read => "Прочитанных ответов нет.",
        };
        write!(
            cards,
            "<div class=\"notifications-empty-state inbox-empty\"><strong>{message}</strong></div>"
        )
        .expect("String");
    }
    let mut tabs = String::new();
    for (filter, label) in [
        (InboxFilter::All, "Все"),
        (InboxFilter::Unread, "Непрочитанные"),
        (InboxFilter::Read, "Прочитанные"),
    ] {
        let (active, current) = if page.filter == filter {
            (" is-active", " aria-current=\"page\"")
        } else {
            ("", "")
        };
        write!(
            tabs,
            "<a class=\"notifications-tab{active}\" href=\"/me/inbox?filter={}\"{current}>{label}</a>",
            filter.as_str(),
        )
        .expect("String");
    }
    let next_link = page.next_after.map_or_else(String::new, |after| {
        format!("<nav class=\"inbox-pagination\" aria-label=\"Страницы обсуждений\"><a class=\"ui-button ui-button--ghost\" href=\"/me/inbox?filter={}&amp;after={after}\">Следующие ответы</a></nav>", page.filter.as_str())
    });
    let body = format!(
        "<header class=\"ui-page-header\"><div class=\"ui-page-header__content\"><h1 class=\"ui-page-header__title\">Входящие обсуждения</h1></div></header><div class=\"notifications-toolbar\"><nav class=\"ui-tabs notifications-tabs\" aria-label=\"Фильтр ответов\">{tabs}</nav></div><section class=\"notifications-feed\" aria-label=\"Полученные ответы и упоминания\">{cards}</section>{next_link}"
    );
    pages::layout(
        "Входящие обсуждения",
        "Полученные ответы на комментарии",
        &pages::account_workspace("/me/inbox", csrf, "inbox-page", &body),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn e_03_inbox_escapes_book_titles_and_renders_read_controls() {
        let item = tor_discussions::repositories::inbox::InboxEntry {
            reply: tor_discussions::repositories::public_book_comments::ReceivedReply {
                comment_id: 26,
                book_id: 4,
                book_title: "<script>secret</script>".into(),
                is_read: false,
            },
            created_at: "2026-10-30T00:00:00Z".into(),
            is_mention: false,
        };
        let page = InboxPage {
            items: vec![item],
            next_after: Some(26),
            filter: InboxFilter::All,
        };
        let html = render(&page, "csrf").0;
        assert!(html.contains("&lt;script&gt;secret&lt;/script&gt;"));
        assert!(!html.contains("<script>secret</script>"));
        assert!(html.contains("/books/4/comments?after=27#comment-26"));
        assert!(html.contains("Отметить прочитанным"));
        assert!(html.contains("Ответить на сообщение №26"));
        assert!(html.contains("name=\"return_to\" value=\"inbox\""));
        assert!(html.contains("after=26"));
        assert!(html.contains("inbox-card is-unread"));
        assert!(html.contains("notifications-tab is-active"));
    }

    #[test]
    fn inbox_empty_filters_use_shared_navigation_and_status() {
        for (filter, message) in [
            (InboxFilter::All, "Ответов пока нет."),
            (InboxFilter::Unread, "Непрочитанных ответов нет."),
            (InboxFilter::Read, "Прочитанных ответов нет."),
        ] {
            let page = InboxPage {
                items: Vec::new(),
                next_after: None,
                filter,
            };
            let html = render(&page, "csrf").0;
            assert!(html.contains("notifications-empty-state inbox-empty"));
            assert!(html.contains(message));
            assert!(html.contains(&format!(
                "class=\"notifications-tab is-active\" href=\"/me/inbox?filter={}\" aria-current=\"page\"",
                filter.as_str()
            )));
            assert_eq!(html.matches("notifications-tab is-active").count(), 1);
            assert!(!html.contains("ui-page-header__kicker"));
            assert!(!html.contains("inbox-pagination"));
        }
    }
}
