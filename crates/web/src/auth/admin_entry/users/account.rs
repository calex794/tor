//! Shared account header and native tabs.
use super::{AdminUserRow, Lookup, PATH, account_state, creation_label, roles};
use crate::pages;
use std::fmt::Write as _;

fn permission_form(row: &AdminUserRow, query: &Lookup, csrf: &str) -> String {
    if row.administrator() {
        return "<p>Администратор имеет разрешение на создание книг по роли.</p>".to_owned();
    }
    let csrf = pages::escape_html(csrf);
    let checked = if row.can_create_books { " checked" } else { "" };
    let action = pages::escape_html(&query.path(Some((row.id, "rights"))));
    format!(
        r#"<form class="admin-form ui-form-panel" method="post" action="{action}">
        <input type="hidden" name="csrf_token" value="{csrf}">
        <input type="hidden" name="user_id" value="{}">
        <input type="hidden" name="expected" value="{}">
        <label class="ui-check-row"><input type="checkbox" name="enabled" value="1"{checked}><span>Разрешить создание книг</span></label>
        <button class="ui-button" type="submit">Сохранить</button></form>"#,
        row.id, row.can_create_books
    )
}

pub(super) fn render(
    row: &AdminUserRow,
    query: &Lookup,
    tab: &str,
    csrf: &str,
    tab_content: &str,
) -> String {
    let name = pages::escape_html(&row.name);
    let back = pages::escape_html(&query.path(None));
    let id = row.id;
    let mut links = String::new();
    for (key, label) in [
        ("main", "Основное"),
        ("rights", "Права"),
        ("books", "Книги"),
        ("messages", "Сообщения"),
        ("sessions", "Сеансы"),
        ("finance", "Финансы"),
        ("support", "Поддержка"),
        ("history", "История"),
    ] {
        let path = query.path(Some((id, key)));
        let current = if tab == key {
            r#" aria-current="page""#
        } else {
            ""
        };
        write!(
            links,
            r#"<a href="{}"{current}>{label}</a>"#,
            pages::escape_html(&path),
        )
        .expect("String");
    }
    let mut body = format!(
        r#"<section class="admin-user-detail"><a href="{back}">К списку пользователей</a><h1>{name} (#{id})</h1>
        <nav class="admin-shell__tabs admin-user-tabs" aria-label="Карточка пользователя">{links}</nav>"#
    );
    if matches!(
        tab,
        "books" | "sessions" | "messages" | "support" | "finance" | "history"
    ) {
        body.push_str(tab_content);
    } else if tab == "rights" {
        write!(
            body,
            "<h2>Права</h2><p>Роли: {}</p><p>Состояние: {}</p><p>Создание книг: {}</p>{}",
            roles(row),
            account_state(row),
            creation_label(row),
            permission_form(row, query, csrf),
        )
        .expect("String");
    } else {
        write!(
            body,
            r#"<dl class="admin-user-facts"><dt>Регистрация (МСК)</dt><dd>{}</dd><dt>Последний вход (МСК)</dt><dd>{}</dd><dt>Роли</dt><dd>{}</dd><dt>Состояние</dt><dd>{}</dd><dt>Книги</dt><dd>{}</dd><dt>Действующие сеансы</dt><dd>{}</dd><dt>Личные диалоги</dt><dd>{}</dd></dl>"#,
            pages::escape_html(&row.created_msk),
            pages::escape_html(row.last_login_msk.as_deref().unwrap_or("Нет данных")),
            roles(row),
            account_state(row),
            row.books,
            row.sessions,
            row.conversations,
        )
        .expect("String");
    }
    body.push_str("</section>");
    body
}
