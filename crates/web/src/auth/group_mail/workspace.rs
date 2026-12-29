//! Shared group list and thread presentation; membership checks remain in HTTP/store.
use super::shell;
use crate::pages::escape_html;
use axum::response::Html;
use std::fmt::Write;
use tor_social::repositories::group_mail::{GroupConversation, GroupMessage};

fn group_row(list: &mut String, group: &GroupConversation, current: bool) {
    let active = if current {
        r#" aria-current="page""#
    } else {
        ""
    };
    let role = if group.is_creator {
        "Создатель"
    } else {
        "Участник"
    };
    write!(
        list,
        r#"<a class="mail-conversation-row" href="/mail/groups/{}"{active}><strong>{}</strong><span class="mail-conversation-state">{role}</span></a>"#,
        group.id,
        escape_html(&group.title)
    )
    .expect("group row");
}

fn group_list(rows: Option<&[GroupConversation]>, current: Option<&GroupConversation>) -> String {
    let mut list = String::from(
        r#"<aside class="mail-conversation-list" aria-label="Групповые переписки"><h2>Переписки</h2>"#,
    );
    let visible = rows.unwrap_or_default();
    if let Some(group) = current
        && !visible.iter().any(|row| row.id == group.id)
    {
        group_row(&mut list, group, true);
    }
    if rows.is_none() {
        list.push_str("<p role=\"status\">Не удалось загрузить список групп.</p>");
    } else if visible.is_empty() && current.is_none() {
        list.push_str("<p>Групповых переписок пока нет.</p>");
    }
    for row in visible {
        group_row(
            &mut list,
            row,
            current.is_some_and(|group| group.id == row.id),
        );
    }
    if current.is_some() {
        list.push_str(r#"<a class="mail-list-more" href="/mail/groups">Список групп</a>"#);
    } else if visible.len() == 50
        && let Some(last) = visible.last()
    {
        write!(
            list,
            r#"<a class="mail-list-more" href="/mail/groups?before={}">Предыдущие группы</a>"#,
            last.id
        )
        .expect("group cursor");
    }
    list.push_str("</aside>");
    list
}

pub(super) fn render_index(
    rows: &[GroupConversation],
    contacts: &[(i64, String)],
    csrf: &str,
) -> Html<String> {
    let mut body = format!(
        r#"<header class="ui-page-header ui-page-header--stackable">
        <div class="ui-page-header__content"><h1 class="ui-page-header__title">Группы</h1></div>
        <div class="ui-page-header__actions">
        <a class="ui-button ui-button--ghost" href="/mail/group-invitations">Приглашения</a>
        <a class="ui-button ui-button--ghost" href="/mail/group-transfers">Передача управления</a>
        </div></header><div class="mail-workspace">{}<section class="mail-thread"><h2>Создать группу</h2>"#,
        group_list(Some(rows), None)
    );
    if contacts.is_empty() {
        body.push_str(
            "<p>Для создания группы нужен хотя бы один собеседник из личной почты. Начните переписку через профиль пользователя.</p>",
        );
    } else {
        write!(
            body,
            r#"<form method="post" action="/mail/groups" class="comments-form"><label for="group-title">Название</label><input id="group-title" class="ui-input" name="title" maxlength="120" required><input type="hidden" name="csrf_token" value="{}">"#,
            escape_html(csrf)
        )
        .expect("group create form");
        for (field, caption, required) in [
            ("peer_one", "Первый участник", "required"),
            ("peer_two", "Второй участник (необязательно)", ""),
        ] {
            write!(
                body,
                r#"<label for="{field}">{caption}</label><select class="ui-select" id="{field}" name="{field}" {required}><option value="">Выберите собеседника</option>"#
            )
            .expect("group peer selector");
            for (id, name) in contacts {
                write!(
                    body,
                    r#"<option value="{id}">{}</option>"#,
                    escape_html(name)
                )
                .expect("group peer option");
            }
            body.push_str("</select>");
        }
        body.push_str(r#"<button class="ui-button ui-button--primary" type="submit">Создать группу</button></form>"#);
    }
    body.push_str("</section></div>");
    shell("/mail/groups", csrf, &body)
}

pub(super) fn render_detail(
    group: &GroupConversation,
    sidebar: Option<&[GroupConversation]>,
    messages: &[GroupMessage],
    members: &[(i64, String)],
    csrf: &str,
    command_key: &str,
    actor: i64,
) -> Html<String> {
    let id = group.id;
    let last = messages.last().map_or(0, |message| message.id);
    let list = group_list(sidebar, Some(group));
    let mut body = format!(
        r#"<div class="mail-workspace mail-workspace--thread">{list}<section class="mail-thread"><header class="mail-thread-header"><a class="mail-thread-back" href="/mail/groups">Все группы</a><h1 class="ui-page-header__title">{}</h1><p><a href="/mail/group-transfers">Предложения управления</a></p></header>"#,
        escape_html(&group.title)
    );
    write!(
        body,
        r#"<div class="group-participants"><h2>Участники ({})</h2><ul>"#,
        members.len()
    )
    .expect("group member count");
    for (member_id, name) in members {
        let suffix = if *member_id == actor { " (вы)" } else { "" };
        write!(
            body,
            r#"<li data-member-id="{member_id}">{}{suffix}</li>"#,
            escape_html(name)
        )
        .expect("group member");
    }
    body.push_str("</ul></div>");
    write!(
        body,
        r#"<div class="mail-thread-messages mail-thread-messages--scroll" id="group-messages" role="region" tabindex="0" data-group-id="{id}" data-actor-id="{actor}" data-last-id="{last}" aria-label="Сообщения группы"><p class="mail-thread-empty">Сообщений пока нет.</p>"#
    )
    .expect("group transcript");
    for message in messages {
        let sender: &str = if message.sender_id == actor {
            "Вы"
        } else {
            &message.sender_name
        };
        let direction = if message.sender_id == actor {
            "outgoing"
        } else {
            "incoming"
        };
        write!(
            body,
            r#"<article class="mail-message mail-message--{direction}" data-message-id="{}"><strong>{}</strong><p class="mail-message-body">{}</p></article>"#,
            message.id,
            escape_html(sender),
            escape_html(&message.body)
        )
        .expect("group message");
    }
    if messages.len() == 50
        && let Some(first) = messages.first()
    {
        write!(
                body,
                r#"<a id="group-load-older" data-before-id="{}" href="/mail/groups/{id}?before={}">Предыдущие сообщения</a>"#,
                first.id,
                first.id
            )
            .expect("group message cursor");
    }
    let raw_csrf = csrf;
    let csrf = escape_html(csrf);
    write!(
        body,
        r#"</div><form class="comments-form mail-composer" method="post" action="/mail/groups/{id}/messages"><label for="group-message-body">Сообщение</label><textarea id="group-message-body" name="body" class="ui-textarea" rows="3" required></textarea><input type="hidden" name="command_key" value="{}"><input type="hidden" name="csrf_token" value="{csrf}"><button class="ui-button ui-button--primary" type="submit">Отправить сообщение</button></form><details class="mail-secondary-actions"><summary class="ui-button ui-button--ghost">Управление группой</summary><div class="mail-thread-actions">"#,
        escape_html(command_key)
    )
    .expect("group send form");
    if group.is_creator {
        write!(
            body,
            r#"<p><a href="/mail/groups/{id}/invite">Пригласить участника</a></p>"#
        )
        .expect("invite link");
        if members.len() > 1 {
            write!(
                body,
                r#"<form method="post" action="/mail/groups/{id}/transfer"><label for="group-new-creator">Новый создатель группы</label><select class="ui-select" id="group-new-creator" name="new_creator_id" required><option value="">Выберите участника</option>"#
            )
            .expect("creator transfer form");
            for (member_id, name) in members {
                if *member_id != actor {
                    write!(
                        body,
                        r#"<option value="{member_id}">{}</option>"#,
                        escape_html(name)
                    )
                    .expect("creator transfer option");
                }
            }
            write!(
                body,
                r#"</select><input type="hidden" name="csrf_token" value="{csrf}"><button class="ui-button ui-button--ghost" type="submit">Предложить управление</button></form>"#
            )
            .expect("creator transfer action");
            body.push_str("<p>Роль перейдёт участнику только после его явного согласия. До принятия управление остаётся у вас.</p>");
        }
        if members.len() == 1 {
            write!(
                body,
                r#"<section aria-label="Удаление группы"><p>Вы остались единственным участником. Удаление группы безвозвратно удалит переписку и приглашения. Введите DELETE для подтверждения.</p><form method="post" action="/mail/groups/{id}/disband"><label for="group-disband-confirm">Подтверждение удаления</label><input id="group-disband-confirm" name="confirmation" type="text" required autocomplete="off"><input type="hidden" name="csrf_token" value="{csrf}"><button class="ui-button ui-button--ghost" type="submit">Удалить группу и историю</button></form></section>"#
            )
            .expect("group disband form");
        } else {
            body.push_str("<p>Создатель не может выйти. Предложите управление другому участнику и получите его согласие либо дождитесь выхода остальных для удаления группы.</p>");
        }
    } else {
        write!(
            body,
            r#"<form method="post" action="/mail/groups/{id}/leave"><input type="hidden" name="csrf_token" value="{csrf}"><button class="ui-button ui-button--ghost" type="submit">Выйти из группы</button></form>"#
        )
        .expect("leave form");
    }
    body.push_str(r#"</div></details><p id="group-live-status" role="status"></p></section></div><script defer src="/assets/mail.js"></script>"#);
    shell("/mail/groups/thread", raw_csrf, &body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn e_08_group_pages_escape_untrusted_titles_and_messages() {
        let group = GroupConversation {
            id: 5,
            title: "<script>unsafe</script>".to_owned(),
            is_creator: false,
        };
        let messages = vec![GroupMessage {
            id: 7,
            sender_id: 2,
            body: "<img src=x onerror=alert(1)>".to_owned(),
            sender_name: "<iframe src=evil>".to_owned(),
        }];
        let members = vec![(1, "<svg onload=alert(1)>".to_owned())];
        let html = render_detail(
            &group,
            None,
            &messages,
            &members,
            "<csrf>",
            &"x".repeat(43),
            1,
        )
        .0;
        assert!(html.contains("&lt;script&gt;unsafe&lt;/script&gt;"));
        assert!(html.contains("Участники (1)"));
        assert!(html.contains("Не удалось загрузить список групп."));
        assert!(html.contains("href=\"/mail/groups/5\" aria-current=\"page\""));
        let sidebar = group_list(None, Some(&group));
        assert_eq!(sidebar.matches("aria-current=\"page\"").count(), 1);
        assert!(html.contains("&lt;svg onload=alert(1)&gt;"));
        assert!(!html.contains("<svg onload=alert(1)>"));
        assert!(html.contains("&lt;img src=x onerror=alert(1)&gt;"));
        assert!(html.contains("&lt;iframe src=evil&gt;"));
        assert!(!html.contains("<iframe src=evil>"));
        assert!(!html.contains("<script>unsafe</script>"));
        assert!(!html.contains("<img src=x onerror=alert(1)>"));
        assert!(html.contains("name=\"csrf_token\" value=\"&lt;csrf&gt;\""));
    }
}
