use crate::pages::{admin_shell, escape_html, layout};
use axum::response::Html;
use std::fmt::Write;
use tor_support::domain::{Chat, MessagePage};

pub(super) fn invalid_message(body: &str, csrf: &str, base: &str) -> Html<String> {
    let (minimum, instruction) = if base == "/support" {
        (
            50,
            "Введите минимум 50 непробельных символов, не более 4000 всего.",
        )
    } else {
        (1, "Введите от 1 до 4000 символов.")
    };
    layout("Не удалось отправить сообщение","Проверьте текст обращения.",&format!(
        "<section class=\"me-page\"><div class=\"container\"><h1>Не удалось отправить сообщение</h1><p role=\"alert\">{instruction} Текст не отправлен; его можно исправить ниже.</p><form class=\"auth-form\" method=\"post\" action=\"{base}/messages\"><label for=\"support-body\">Ваше сообщение</label><textarea class=\"ui-textarea\" id=\"support-body\" name=\"body\" rows=\"8\" required minlength=\"{minimum}\" maxlength=\"4000\">{}</textarea><input type=\"hidden\" name=\"csrf_token\" value=\"{}\"><button class=\"ui-button ui-button--primary\">Отправить сообщение</button></form><p><a href=\"{base}\">Вернуться к переписке</a></p></div></section>",escape_html(body),escape_html(csrf)))
}

fn support_row(
    list: &mut String,
    chat: &Chat,
    name: &str,
    active: bool,
    awaiting_reply: Option<bool>,
) {
    let current = if active {
        r#" aria-current="page""#
    } else {
        ""
    };
    let id = chat.id;
    let unread = if chat.unread {
        "Не прочитано"
    } else {
        "Прочитано"
    };
    let lifecycle = match (chat.is_closed, awaiting_reply) {
        (true, _) => "Закрыто",
        (false, Some(true)) => "Ожидает ответа",
        (false, Some(false)) => "Ответ отправлен",
        (false, None) => "Открыто",
    };
    let waiting_class = if awaiting_reply == Some(true) {
        " support-awaiting-reply"
    } else {
        ""
    };
    write!(
        list,
        r#"<a class="mail-conversation-row" href="/odmen/support/{id}"{current} aria-labelledby="support-name-{id}" aria-describedby="support-state-{id} support-preview-{id}"><strong id="support-name-{id}">{}</strong><p id="support-preview-{id}" class="mail-conversation-preview">{}</p><span id="support-state-{id}" class="mail-conversation-state{waiting_class}">{lifecycle} · {unread}</span></a>"#,
        escape_html(name),
        escape_html(&chat.last_message_preview)
    )
    .expect("support row");
}

fn selected_name(data: &Chat, rows: &[(Chat, String)]) -> String {
    if let Some((_, name)) = rows.iter().find(|(row, _)| row.id == data.id) {
        return name.clone();
    }
    if data.requester_id.is_none() {
        data.guest_alias.clone()
    } else {
        format!("Обращение №{}", data.id)
    }
}

fn support_list(
    rows: Option<&[(Chat, String)]>,
    selected: Option<&Chat>,
    waiting: Option<&[i64]>,
    filter: &str,
) -> String {
    let mut list = String::from(
        r#"<aside class="mail-conversation-list" aria-label="Обращения в поддержку"><h2>Обращения</h2>"#,
    );
    let visible = rows.unwrap_or_default();
    if let Some(chat) = selected
        && !visible.iter().any(|(row, _)| row.id == chat.id)
    {
        support_row(&mut list, chat, &selected_name(chat, visible), true, None);
    }
    if rows.is_none() {
        list.push_str("<p role=\"status\">Не удалось загрузить список обращений.</p>");
    } else if visible.is_empty() && selected.is_none() {
        list.push_str("<p>Обращений пока нет.</p>");
    }
    for (chat, name) in visible {
        let active = selected.is_some_and(|row| row.id == chat.id);
        support_row(
            &mut list,
            selected.filter(|row| row.id == chat.id).unwrap_or(chat),
            name,
            active,
            waiting.map(|ids| ids.contains(&chat.id)),
        );
    }
    if selected.is_some() {
        list.push_str(r#"<a class="mail-list-more" href="/odmen/support">Список обращений</a>"#);
    } else if visible.len() == 100
        && let Some((last, _)) = visible.last()
    {
        write!(
            list,
            r#"<a class="mail-list-more" href="/odmen/support?state={filter}&amp;before={}">Следующие обращения</a>"#,
            last.id
        )
        .expect("support next");
    }
    list.push_str("</aside>");
    list
}

pub(super) fn chat(
    data: &MessagePage,
    csrf: &str,
    admin: bool,
    sidebar: Option<&[(Chat, String)]>,
) -> Html<String> {
    chat_with_attention(data, csrf, admin, sidebar, None, None)
}

pub(super) fn chat_with_attention(
    data: &MessagePage,
    csrf: &str,
    admin: bool,
    sidebar: Option<&[(Chat, String)]>,
    waiting: Option<&[i64]>,
    awaiting: Option<i64>,
) -> Html<String> {
    let base = if admin {
        format!("/odmen/support/{}", data.chat.id)
    } else {
        "/support".into()
    };
    let mut body = String::from(r#"<section class="me-page mail-page"><div class="container">"#);
    if admin {
        write!(
            body,
            r#"<div class="mail-workspace mail-workspace--thread support-workspace">{}<section class="mail-thread"><header class="mail-thread-header"><a class="mail-thread-back" href="/odmen/support">Все обращения</a><h1 class="ui-page-header__title">{}</h1>"#,
            support_list(sidebar, Some(&data.chat), waiting, "all"),
            escape_html(&selected_name(&data.chat, sidebar.unwrap_or_default()))
        )
        .expect("support workspace");
        if let Some(user) = data.chat.requester_id {
            write!(
                body,
                r#"<p><a href="/odmen/users?user_id={user}&amp;tab=support">Карточка пользователя (#{user})</a></p>"#
            ).expect("support account");
        }
    } else {
        body.push_str(r#"<section class="mail-thread support-user-thread"><header class="mail-thread-header"><h1 class="ui-page-header__title">Поддержка</h1>"#);
        if data.chat.requester_id.is_none() {
            write!(body,"<p>{}. Если войдёте, переписка сохранится. Без входа она удалится через 30 дней.</p><p><a href=\"/login\">Войти в учётную запись</a></p>",escape_html(&data.chat.guest_alias)).expect("support alias");
        } else {
            body.push_str("<p>Вы пишете из своей учётной записи.</p>");
        }
    }
    if data.is_draft() {
        body.push_str("<p>Обращение будет создано после отправки первого сообщения.</p>");
    } else if data.chat.is_closed {
        body.push_str("<p data-support-status>Статус: закрыто.</p>");
    } else {
        body.push_str("<p data-support-status>Статус: открыто.</p>");
    }
    if admin {
        let (action, title) = if data.chat.is_closed {
            ("reopen", "Повторно открыть обращение")
        } else {
            ("close", "Закрыть обращение")
        };
        write!(
            body,
            r#"<form method="post" action="{base}/{action}"><input type="hidden" name="csrf_token" value="{}"><input type="hidden" name="expected_revision" value="{}"><button type="submit" class="ui-button">{title}</button></form>"#,
            escape_html(csrf), data.chat.status_revision
        ).expect("support lifecycle");
        if data.chat.is_closed {
            body.push_str("<p>Чтобы отправить ответ, сначала откройте обращение.</p>");
        }
    } else if data.chat.is_closed {
        body.push_str("<p>Обращение закрыто. Новое сообщение автоматически откроет его снова.</p>");
    }
    body.push_str("</header>");
    if data.has_more
        && let Some(m) = data.messages.first()
    {
        write!(
            body,
            r#"<a class="mail-list-more" href="{base}?before_id={}">Предыдущие сообщения</a>"#,
            m.id
        )
        .expect("support cursor");
    }
    if admin {
        write!(body,r#"<div class="mail-thread-messages" id="support-messages" data-admin-support-thread data-poll-url="{base}/messages" aria-live="polite">"#).expect("support admin thread");
    } else {
        body.push_str(
            r#"<div class="mail-thread-messages" id="support-messages" aria-live="polite">"#,
        );
    }
    body.push_str(r#"<p class="mail-thread-empty">Сообщений пока нет.</p>"#);
    for m in &data.messages {
        let support = m.sender_kind == "admin";
        let own = support == admin;
        let direction = if own { "outgoing" } else { "incoming" };
        let sender = if support {
            "Поддержка"
        } else {
            "Обращение"
        };
        let timestamp = escape_html(&m.created_at);
        let displayed_at = m.created_at.get(..16).map_or_else(
            || timestamp.clone(),
            |stamp| format!("{} UTC", escape_html(&stamp.replace('T', " "))),
        );
        write!(body,r#"<article class="mail-message mail-message--{direction}" data-support-message="{}" data-message-id="{}"><strong>{sender}</strong><p class="support-message-body">{}</p><time datetime="{timestamp}">{displayed_at}</time></article>"#,m.id,m.id,escape_html(&m.body)).expect("support message");
    }
    body.push_str("</div>");
    if !admin || !data.chat.is_closed {
        let minimum = if admin { 1 } else { 50 };
        let hint = if admin {
            ""
        } else {
            r#"<p id="support-length-hint">Минимум 50 непробельных символов, не более 4000 всего.</p>"#
        };
        let described_by = if admin {
            ""
        } else {
            r#" aria-describedby="support-length-hint""#
        };
        write!(body,r#"<form method="post" action="{base}/messages" class="comments-form mail-composer" data-admin-support-form><label for="support-body">Ваше сообщение</label>{hint}<textarea class="ui-textarea" id="support-body" name="body" data-admin-support-input rows="4" required minlength="{minimum}" maxlength="4000"{described_by}></textarea><input type="hidden" name="csrf_token" value="{}"><input type="hidden" name="client_message_id" data-admin-support-client-id value="{}"><input type="hidden" name="website" value=""><button class="ui-button ui-button--primary" data-admin-support-submit>Отправить сообщение</button></form>"#,escape_html(csrf),tor_accounts::services::security::generate_session_token()).expect("support form");
    }
    if admin {
        body.push_str(r#"<p data-admin-support-error role="alert" hidden></p>"#);
    }
    body.push_str(r#"<div class="mail-thread-actions">"#);
    if admin && let Some(last) = data.messages.last() {
        write!(body,r#"<form method="post" action="{base}/read"><input type="hidden" name="csrf_token" value="{}"><input type="hidden" name="message_id" value="{}"><button type="submit" class="ui-button ui-button--ghost">Отметить обращение прочитанным</button></form>"#,escape_html(csrf),last.id).expect("support read form");
    }
    write!(
        body,
        r#"<a class="mail-list-more" href="{base}">Обновить переписку</a></div></section>"#
    )
    .expect("support refresh");
    if admin {
        body.push_str(r#"</div><script src="/assets/odmen-support.js" defer></script>"#);
    }
    body.push_str("</div></section>");
    if admin {
        body = admin_shell::render_support_workspace("/odmen/support", &body, awaiting);
    }
    layout("Поддержка", "Переписка со службой поддержки.", &body)
}

pub(super) fn index(
    chats: &[(Chat, String)],
    waiting: &[i64],
    awaiting: i64,
    filter: &str,
) -> Html<String> {
    let mut options = String::new();
    for (value, label) in [
        ("all", "Все обращения"),
        ("waiting", "Ожидают ответа"),
        ("answered", "Ответ отправлен"),
        ("closed", "Закрытые"),
    ] {
        let selected = if filter == value { " selected" } else { "" };
        write!(options, r#"<option value="{value}"{selected}>{label}</option>"#)
            .expect("support filter");
    }
    let body = format!(
        r#"<section class="me-page"><div class="container"><header class="ui-page-header"><h1 class="ui-page-header__title">Обращения в поддержку</h1></header><form class="support-queue-filter" method="get" action="/odmen/support"><label for="support-state">Состояние</label><select class="ui-select" id="support-state" name="state">{options}</select><button class="ui-button" type="submit">Показать</button></form><div class="mail-workspace support-workspace">{}<section class="mail-thread mail-index-hint"><h2>Выберите обращение</h2><p>Откройте переписку из списка, чтобы прочитать её и ответить.</p></section></div></div></section><script src="/assets/odmen-support.js" defer></script>"#,
        support_list(Some(chats), None, Some(waiting), filter)
    );
    layout(
        "Поддержка",
        "Обращения пользователей.",
        &admin_shell::render_support_workspace("/odmen/support", &body, Some(awaiting)),
    )
}
