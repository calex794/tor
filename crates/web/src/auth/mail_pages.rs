use crate::pages::{escape_html, layout};
use axum::response::Html;
use std::fmt::Write;
use tor_social::domain::{Conversation, MessagePage};
use tor_social::repositories::friendships::FriendState;

fn shell(active: &str, csrf: &str, body: &str) -> Html<String> {
    let tabs = crate::pages::account::section_tabs::mail(active);
    let body = format!("{tabs}{body}");
    layout(
        "Личная почта",
        "Личные диалоги и сообщения.",
        &crate::pages::account_workspace(active, csrf, "mail-page", &body),
    )
}

fn conversation_list(
    rows: Option<&[(Conversation, String)]>,
    limit: u16,
    current: Option<(i64, &str)>,
) -> String {
    let mut list = String::from(
        r#"<aside class="mail-conversation-list" aria-label="Переписки"><h2>Диалоги</h2>"#,
    );
    let visible = rows.unwrap_or_default();
    if let Some((id, name)) = current
        && !visible.iter().any(|(row, _)| row.id == id)
    {
        write!(
                list,
                r#"<a class="mail-conversation-row" href="/mail/{id}" aria-current="page"><strong>{}</strong></a>"#,
                escape_html(name)
            )
            .expect("current conversation");
    }
    if rows.is_none() {
        list.push_str("<p>Не удалось загрузить список диалогов.</p>");
    } else if visible.is_empty() && current.is_none() {
        list.push_str("<p>Диалогов пока нет.</p>");
    }
    for (c, name) in visible {
        let active = if current.is_some_and(|(id, _)| id == c.id) {
            r#" aria-current="page""#
        } else {
            ""
        };
        let preview = if c.last_message_preview.is_empty() {
            "Сообщений пока нет"
        } else {
            &c.last_message_preview
        };
        write!(
            list,
            r#"<a class="mail-conversation-row" href="/mail/{}"{active}><strong>{}</strong><p class="mail-conversation-preview">{}</p><time title="Московское время (UTC+3)">{}</time>"#,
            c.id,
            escape_html(name),
            escape_html(preview),
            escape_html(&c.last_message_at)
        )
        .expect("mail row");
        if c.blocked {
            list.push_str(
                r#"<span class="mail-conversation-state">Новые сообщения заблокированы</span>"#,
            );
        }
        list.push_str("</a>");
    }
    if current.is_some() {
        list.push_str(r#"<a class="mail-list-more" href="/mail">Список диалогов</a>"#);
    } else if visible.len() == usize::from(limit)
        && let Some((last, _)) = visible.last()
    {
        write!(
                list,
                r#"<a class="mail-list-more" href="/mail?after_id={}&amp;limit={limit}">Следующие диалоги</a>"#,
                last.id
            )
            .expect("mail cursor");
    }
    list.push_str("</aside>");
    list
}

pub(super) fn index(
    rows: &[(Conversation, String)],
    limit: u16,
    error: Option<&str>,
    csrf: &str,
) -> Html<String> {
    let mut body = String::from(
        r#"<header class="ui-page-header"><div class="ui-page-header__content"><h1 class="ui-page-header__title">Личная почта</h1></div></header>"#,
    );
    if error == Some("blocked") {
        body.push_str("<p role=\"alert\">Переписка заблокирована.</p>");
    }
    if rows.is_empty() {
        body.push_str(r#"<section class="ui-empty-state"><h2 class="ui-empty-state__title">Диалогов пока нет.</h2><p class="ui-empty-state__text">Начать переписку можно из профиля пользователя.</p></section>"#);
    } else {
        write!(
            body,
            r#"<div class="mail-workspace mail-workspace--index">{}<section class="mail-thread mail-index-hint"><h2>Выберите диалог</h2><p>Откройте переписку из списка.</p></section></div>"#,
            conversation_list(Some(rows), limit, None)
        )
        .expect("mail index");
    }
    shell("/mail", csrf, &body)
}

pub(super) struct ThreadSidebar<'a> {
    pub(super) peer_name: &'a str,
    pub(super) rows: Option<&'a [(Conversation, String)]>,
}

pub(super) fn conversation(
    actor: i64,
    id: i64,
    page: &MessagePage,
    enriched: &[super::mail_book_previews::PreviewedText],
    sidebar: ThreadSidebar<'_>,
    csrf: &str,
    friend_state: FriendState,
) -> Html<String> {
    let raw_csrf = csrf;
    let csrf = escape_html(csrf);
    let list = conversation_list(sidebar.rows, 30, Some((id, sidebar.peer_name)));
    let peer_name = escape_html(sidebar.peer_name);
    let last = page.items.last().map_or(0, |m| m.id);
    let mut body = format!(
        r##"<div class="mail-workspace mail-workspace--thread">{list}<section class="mail-thread"><header class="mail-thread-header"><a class="mail-thread-back" href="/mail">Все диалоги</a><h1 class="ui-page-header__title">{peer_name}</h1><p>Время сообщений — МСК · <a href="#mail-latest">К последним сообщениям</a></p></header><p id="mail-status" role="status"></p><div class="mail-thread-messages mail-thread-messages--scroll" id="mail-messages" role="region" aria-label="История личной переписки" tabindex="0" data-conversation="{id}" data-last-id="{last}" data-actor="{actor}" data-peer-name="{peer_name}" aria-live="polite">"##
    );
    for (index, m) in page.items.iter().enumerate() {
        let sender = if m.sender_id == actor {
            "Вы"
        } else {
            &peer_name
        };
        let direction = if m.sender_id == actor {
            "outgoing"
        } else {
            "incoming"
        };
        let view = enriched.get(index);
        let body_text = view.map_or(m.body.as_str(), |p| p.body_without_book_links.as_str());
        write!(
            body,
            "<article class=\"mail-message mail-message--{direction}\" data-message-id=\"{}\"><strong>{sender}</strong><p class=\"mail-message-body\">{}</p>",
            m.id,
            escape_html(body_text)
        )
        .expect("mail message");
        if let Some(view) = view {
            for preview in &view.book_previews {
                write!(
                    body,
                    "<a class=\"mail-book-preview\" data-mail-book-preview=\"{}\" href=\"{}\">",
                    escape_html(&preview.book_ref),
                    escape_html(&preview.url)
                )
                .expect("mail preview link");
                if !preview.cover_url.is_empty() {
                    write!(
                        body,
                        "<img src=\"{}\" alt=\"\" loading=\"lazy\">",
                        escape_html(&preview.cover_url)
                    )
                    .expect("mail preview cover");
                }
                write!(body, "<span>{}</span></a>", escape_html(&preview.title))
                    .expect("mail preview title");
            }
        }
        write!(
            body,
            "<time datetime=\"{}\">{}</time></article>",
            escape_html(&m.created_at),
            escape_html(&m.created_at_display)
        )
        .expect("mail message time");
    }
    body.push_str(r#"<p class="mail-thread-empty">Сообщений пока нет.</p><span id="mail-latest" tabindex="-1"></span></div>"#);
    if page.has_more
        && let Some(first) = page.items.first()
    {
        write!(
                body,
                "<a id=\"mail-load-older\" href=\"/mail/{id}?before_id={}\" data-before-id=\"{}\">Предыдущие сообщения</a>",
                first.id, first.id
            )
            .expect("mail cursor");
    }
    if page.blocked {
        body.push_str("<p>Новые сообщения заблокированы.</p>");
    } else {
        write!(body,"<form class=\"comments-form mail-composer\" action=\"/mail/{id}/messages\" method=\"post\" data-mail-compose><label for=\"mail-body\">Ваше сообщение</label><textarea class=\"ui-textarea comments-form__input\" id=\"mail-body\" name=\"body\" data-mail-compose-textarea rows=\"3\" required></textarea><input type=\"hidden\" name=\"client_message_id\" value=\"\" data-mail-client-message-id><input type=\"hidden\" name=\"csrf_token\" value=\"{csrf}\"><button class=\"ui-button ui-button--primary\" type=\"submit\" data-mail-compose-submit>Отправить сообщение</button><p id=\"mail-send-error\" role=\"alert\" hidden></p></form>").expect("mail form");
    }
    if friend_state == FriendState::Outgoing {
        body.push_str("<p>Заявка уже отправлена.</p>");
    }
    body.push_str(r#"<details class="mail-secondary-actions"><summary class="ui-button ui-button--ghost">Действия с диалогом</summary><div class="mail-thread-actions">"#);
    let peer = page.peer_id;
    let friend_action = match friend_state {
        FriendState::None => Some(("friend", "Добавить в друзья")),
        FriendState::Incoming => Some(("friend", "Принять в друзья")),
        FriendState::Friends => Some(("unfriend", "Удалить из друзей")),
        FriendState::Outgoing => Some(("unfriend", "Отменить заявку")),
        _ => None,
    };
    if let Some((suffix, label)) = friend_action {
        write!(body, "<form method=\"post\" action=\"/users/{peer}/{suffix}\"><input type=\"hidden\" name=\"csrf_token\" value=\"{csrf}\"><button class=\"ui-button ui-button--ghost\" type=\"submit\">{label}</button></form>").expect("friendship action");
    }
    if friend_state == FriendState::Incoming {
        write!(
            body,
            "<form method=\"post\" action=\"/users/{peer}/unfriend\"><input type=\"hidden\" name=\"csrf_token\" value=\"{csrf}\"><button class=\"ui-button ui-button--ghost\" type=\"submit\">Отклонить заявку</button></form>"
        )
        .expect("String");
    }
    let (value, label) = if page.blocked_by_me {
        ("false", "Снять мою блокировку")
    } else {
        ("true", "Заблокировать собеседника")
    };
    write!(body,"<form action=\"/mail/{id}/block\" method=\"post\"><input type=\"hidden\" name=\"blocked\" value=\"{value}\"><input type=\"hidden\" name=\"csrf_token\" value=\"{csrf}\"><button class=\"ui-button ui-button--ghost\" type=\"submit\">{label}</button></form></div></details></section></div><script defer src=\"/assets/mail.js\"></script>").expect("mail block");
    shell("/mail/thread", raw_csrf, &body)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn e_08_plain_text_never_becomes_html_or_a_private_preview() {
        let page = MessagePage {
            items: vec![tor_social::domain::Message {
                id: 1,
                sender_id: 2,
                body: "<img onerror=alert(1)> /books/secret".into(),
                created_at: "2026-10-30T00:00:00Z".into(),
                created_at_display: "30.10.2026 03:00".into(),
            }],
            peer_id: 2,
            blocked: false,
            blocked_by_me: false,
            has_more: false,
        };
        let html = conversation(
            1,
            1,
            &page,
            &[],
            ThreadSidebar {
                peer_name: "Peer <safe>",
                rows: None,
            },
            "csrf",
            FriendState::None,
        )
        .0;
        assert!(html.contains("&lt;img onerror=alert(1)&gt;"));
        assert!(!html.contains("<img onerror"));
        assert!(!html.contains("name=\"command_key\""));
        assert!(html.contains("mail-message--incoming"));
        assert!(html.contains(r#"aria-current="page""#));
        assert!(html.contains("Не удалось загрузить список диалогов."));
        assert!(!html.contains("href=\"/books/secret"));
    }

    #[test]
    fn e08_preview_title_is_escaped_in_server_rendering() {
        let page = MessagePage {
            items: vec![tor_social::domain::Message {
                id: 10,
                sender_id: 2,
                body: "/books/12".into(),
                created_at: "now".into(),
                created_at_display: "now".into(),
            }],
            peer_id: 2,
            blocked: false,
            blocked_by_me: false,
            has_more: false,
        };
        let view = super::super::mail_book_previews::PreviewedText {
            body_without_book_links: String::new(),
            book_previews: vec![super::super::mail_book_previews::MailBookPreview {
                book_ref: "12".into(),
                title: "<img onerror=alert(1)>".into(),
                url: "/books/12".into(),
                cover_url: String::new(),
            }],
        };
        let html = conversation(
            1,
            1,
            &page,
            &[view],
            ThreadSidebar {
                peer_name: "Peer",
                rows: None,
            },
            "csrf",
            FriendState::None,
        )
        .0;
        assert!(html.contains("&lt;img onerror=alert(1)&gt;"));
        assert!(html.contains("data-mail-book-preview=\"12\""));
        assert!(!html.contains("<img onerror="));
    }
}
