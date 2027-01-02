//! Presentation and typed filter/return state for the administrative user registry.
use crate::pages;
use axum::http::StatusCode;
use serde::Deserialize;
use std::fmt::Write as _;
use tor_accounts::repositories::admin_users::{
    AdminUserRow, AdminUsersPage, UserCursor, UserFilters,
};

const PATH: &str = "/odmen/users";

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Lookup {
    q: Option<String>,
    user_id: Option<i64>,
    tab: Option<String>,
    role: Option<String>,
    state: Option<String>,
    creation: Option<String>,
    conversations: Option<String>,
    sort: Option<String>,
    size: Option<u16>,
    cursor_key: Option<String>,
    cursor_id: Option<i64>,
    direction: Option<String>,
    book_before: Option<i64>,
    book_after: Option<i64>,
}

fn present(value: &Option<String>) -> Option<&str> {
    value.as_deref().filter(|value| !value.is_empty())
}

fn yes_no(value: Option<&str>) -> Result<Option<bool>, StatusCode> {
    match value {
        None => Ok(None),
        Some("yes") => Ok(Some(true)),
        Some("no") => Ok(Some(false)),
        _ => Err(StatusCode::BAD_REQUEST),
    }
}

impl Lookup {
    /// Existing numeric q links keep their account-detail behavior. The new
    /// search form always supplies size, so numeric searches show the registry.
    fn legacy_target(&self) -> Option<i64> {
        if self.user_id.is_some()
            || self.tab.is_some()
            || self.role.is_some()
            || self.state.is_some()
            || self.creation.is_some()
            || self.conversations.is_some()
            || self.sort.is_some()
            || self.size.is_some()
            || self.cursor_key.is_some()
            || self.cursor_id.is_some()
            || self.direction.is_some()
            || self.book_before.is_some()
            || self.book_after.is_some()
        {
            return None;
        }
        self.q
            .as_deref()
            .and_then(|q| q.trim().parse::<i64>().ok())
            .filter(|id| *id > 0)
    }

    pub(super) fn target(&self) -> Option<i64> {
        self.user_id.or_else(|| self.legacy_target())
    }

    pub(super) fn tab(&self) -> Result<&str, StatusCode> {
        match (self.target(), self.tab.as_deref()) {
            (None, None) => Ok("list"),
            (Some(_), None) if self.legacy_target().is_some() => Ok("rights"),
            (Some(_), None | Some("main")) => Ok("main"),
            (Some(_), Some("rights")) => Ok("rights"),
            (Some(_), Some("books")) => Ok("books"),
            (Some(_), Some("sessions")) => Ok("sessions"),
            _ => Err(StatusCode::BAD_REQUEST),
        }
    }

    pub(super) fn filters(&self) -> Result<UserFilters<'_>, StatusCode> {
        if (self.book_before.is_some() || self.book_after.is_some()) && self.tab()? != "books" {
            return Err(StatusCode::BAD_REQUEST);
        }
        self.book_cursors()?;
        let cursor = match (&self.cursor_key, self.cursor_id, self.direction.as_deref()) {
            (None, None, None) => None,
            (Some(key), Some(id), Some("next" | "previous")) => Some(UserCursor {
                key,
                id,
                backwards: self.direction.as_deref() == Some("previous"),
            }),
            _ => return Err(StatusCode::BAD_REQUEST),
        };
        let filters = UserFilters {
            target: None,
            search: present(&self.q),
            role: present(&self.role),
            state: present(&self.state),
            creation: yes_no(present(&self.creation))?,
            conversations: yes_no(present(&self.conversations))?,
            sort: present(&self.sort).unwrap_or("newest"),
            cursor,
            size: self.size.unwrap_or(20),
        };
        filters.validate().map_err(|_| StatusCode::BAD_REQUEST)?;
        if let Some(target) = self.target() {
            let exact = UserFilters {
                target: Some(target),
                search: None,
                role: None,
                state: None,
                creation: None,
                conversations: None,
                sort: "newest",
                cursor: None,
                size: 20,
            };
            exact.validate().map_err(|_| StatusCode::BAD_REQUEST)?;
            Ok(exact)
        } else {
            Ok(filters)
        }
    }

    pub(super) fn book_cursors(&self) -> Result<(Option<i64>, Option<i64>), StatusCode> {
        if self.book_before.is_some_and(|id| id <= 0)
            || self.book_after.is_some_and(|id| id <= 0)
            || (self.book_before.is_some() && self.book_after.is_some())
        {
            return Err(StatusCode::BAD_REQUEST);
        }
        Ok((self.book_before, self.book_after))
    }

    pub(super) fn book_path(&self, user: i64, cursor: i64, backwards: bool) -> String {
        let field = if backwards { "book_after" } else { "book_before" };
        format!("{}&{field}={cursor}", self.path(Some((user, "books"))))
    }

    pub(super) fn session_action(&self, user: i64) -> String {
        self.path(Some((user, "sessions")))
            .replacen(PATH, "/odmen/security/sessions", 1)
    }

    /// The legacy POST without query keeps its original response. An embedded
    /// form can return only to this exact account's typed Sessions tab.
    pub(crate) fn session_return(&self, user: i64) -> Result<Option<String>, StatusCode> {
        self.filters()?;
        match (self.target(), self.tab()?) {
            (None, "list") => Ok(None),
            (Some(id), "sessions") if id == user => Ok(Some(self.path(Some((user, "sessions"))))),
            _ => Err(StatusCode::BAD_REQUEST),
        }
    }

    fn retained(&self, include_cursor: bool) -> Vec<(&str, String)> {
        let mut fields = Vec::new();
        if self.legacy_target().is_none() {
            for (name, value) in [
                ("q", self.q.as_deref()),
                ("role", self.role.as_deref()),
                ("state", self.state.as_deref()),
                ("creation", self.creation.as_deref()),
                ("conversations", self.conversations.as_deref()),
                ("sort", self.sort.as_deref()),
            ] {
                if let Some(value) = value.filter(|value| !value.is_empty()) {
                    fields.push((name, value.to_owned()));
                }
            }
        }
        fields.push(("size", self.size.unwrap_or(20).to_string()));
        if include_cursor {
            if let (Some(key), Some(id), Some(direction)) =
                (&self.cursor_key, self.cursor_id, &self.direction)
            {
                fields.push(("cursor_key", key.clone()));
                fields.push(("cursor_id", id.to_string()));
                fields.push(("direction", direction.clone()));
            }
        }
        fields
    }

    pub(super) fn permission_return(&self, user: i64) -> Result<String, StatusCode> {
        self.filters()?;
        match (self.target(), self.tab()?) {
            (None, "list") => Ok(format!("{PATH}?q={user}")),
            (Some(id), "rights") if id == user => Ok(self.path(Some((user, "rights")))),
            _ => Err(StatusCode::BAD_REQUEST),
        }
    }

    fn path(&self, target: Option<(i64, &str)>) -> String {
        let mut fields = self.retained(true);
        if let Some((id, tab)) = target {
            fields.push(("user_id", id.to_string()));
            fields.push(("tab", tab.to_owned()));
        }
        let query = fields
            .iter()
            .map(|(key, value)| format!("{key}={}", encode(value)))
            .collect::<Vec<_>>()
            .join("&");
        format!("{PATH}?{query}")
    }
}

fn encode(value: &str) -> String {
    let mut result = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            result.push(char::from(byte));
        } else {
            write!(result, "%{byte:02X}").expect("String");
        }
    }
    result
}

fn hidden(name: &str, value: &str) -> String {
    format!(
        r#"<input type="hidden" name="{name}" value="{}">"#,
        pages::escape_html(value)
    )
}

fn select(label: &str, name: &str, values: &[(&str, &str)], current: &str) -> String {
    let mut options = String::new();
    for (value, title) in values {
        write!(
            options,
            r#"<option value="{value}"{}>{title}</option>"#,
            if *value == current { " selected" } else { "" }
        )
        .expect("String");
    }
    format!(
        r#"<div class="admin-report-field"><label for="users-{name}">{label}</label><select class="ui-select" id="users-{name}" name="{name}">{options}</select></div>"#
    )
}

fn filters_markup(query: &Lookup) -> String {
    let q = pages::escape_html(query.q.as_deref().unwrap_or(""));
    let role = select(
        "Роль",
        "role",
        &[
            ("", "Все роли"),
            ("user", "Читатель"),
            ("author", "Автор"),
            ("moderator", "Модератор"),
            ("administrator", "Администратор"),
        ],
        query.role.as_deref().unwrap_or(""),
    );
    let state = select(
        "Состояние",
        "state",
        &[
            ("", "Все"),
            ("active", "Активен"),
            ("suspended", "Ограничен"),
            ("closed", "Закрыт"),
        ],
        query.state.as_deref().unwrap_or(""),
    );
    let creation = select(
        "Создание книг",
        "creation",
        &[("", "Все"), ("yes", "Разрешено"), ("no", "Запрещено")],
        query.creation.as_deref().unwrap_or(""),
    );
    let conversations = select(
        "Диалоги",
        "conversations",
        &[("", "Все"), ("yes", "Есть диалоги"), ("no", "Нет диалогов")],
        query.conversations.as_deref().unwrap_or(""),
    );
    let sort = select(
        "Сортировка",
        "sort",
        &[
            ("newest", "Сначала новые"),
            ("oldest", "Сначала старые"),
            ("name", "По нику"),
            ("login", "Последний вход"),
        ],
        query.sort.as_deref().unwrap_or("newest"),
    );
    let size = select(
        "На странице",
        "size",
        &[("20", "20"), ("50", "50"), ("100", "100")],
        &query.size.unwrap_or(20).to_string(),
    );
    format!(
        r#"<form method="get" action="{PATH}" class="admin-report-filters admin-users-filters">
        <div class="admin-report-field"><label for="users-search">Пользователь</label><input id="users-search" class="ui-input" type="search" name="q" value="{q}" placeholder="Ник или ID" maxlength="80"></div>
        {role}{state}{creation}{conversations}{sort}{size}<button class="ui-button" type="submit">Найти</button><a class="ui-button ui-button--ghost" href="{PATH}">Сбросить</a></form>"#
    )
}

fn roles(row: &AdminUserRow) -> String {
    let mut labels = row
        .roles
        .iter()
        .map(|role| match role.as_str() {
            "administrator" => "Администратор",
            "moderator" => "Модератор",
            "author" => "Автор",
            _ => "Другая роль",
        })
        .collect::<Vec<_>>();
    if labels.is_empty() {
        labels.push("Читатель");
    }
    labels.join(", ")
}

fn account_state(row: &AdminUserRow) -> &str {
    match row.account_state.as_str() {
        "active" => "Активен",
        "suspended" => "Ограничен",
        "closed" => "Закрыт",
        _ => "Неизвестно",
    }
}

fn creation_label(row: &AdminUserRow) -> &str {
    if row.effective_creation() {
        "Разрешено"
    } else {
        "Запрещено"
    }
}

fn identity(row: &AdminUserRow, query: &Lookup) -> String {
    let name = pages::escape_html(&row.name);
    let initial = pages::escape_html(
        &row.name
            .trim_start_matches('@')
            .chars()
            .next()
            .unwrap_or('?')
            .to_uppercase()
            .collect::<String>(),
    );
    let path = pages::escape_html(&query.path(Some((row.id, "main"))));
    format!(
        r#"<a class="admin-user-identity" href="{path}"><span class="admin-user-initial" aria-hidden="true">{initial}</span><span>{name} (#{})</span></a>"#,
        row.id
    )
}

fn pagination(page: &AdminUsersPage, query: &Lookup) -> String {
    let fields = query
        .retained(false)
        .iter()
        .map(|(name, value)| hidden(name, value))
        .collect::<String>();
    let mut markup = String::new();
    for (enabled, row, direction, label) in [
        (
            page.has_previous,
            page.rows.first(),
            "previous",
            "Предыдущая страница",
        ),
        (
            page.has_next,
            page.rows.last(),
            "next",
            "Следующая страница",
        ),
    ] {
        if enabled && let Some(row) = row {
            write!(
                markup,
                r#"<form method="get" action="{PATH}">{fields}{}{}{}<button class="ui-button ui-button--ghost" type="submit">{label}</button></form>"#,
                hidden("cursor_key", &row.sort_key),
                hidden("cursor_id", &row.id.to_string()),
                hidden("direction", direction),
            )
            .expect("String");
        }
    }
    format!(r#"<div class="admin-control-card__pagination">{markup}</div>"#)
}

pub(super) fn render_list(page: &AdminUsersPage, query: &Lookup) -> String {
    let mut body = format!(
        r#"<section class="admin-users-workspace"><h1>Пользователи</h1>{}"#,
        filters_markup(query)
    );
    if page.rows.is_empty() {
        body.push_str(r#"<p class="admin-report-empty">Пользователи не найдены.</p></section>"#);
        return body;
    }
    body.push_str(r#"<div class="admin-users-table-wrap" tabindex="0" role="region" aria-label="Реестр пользователей"><table class="admin-users-table"><thead><tr><th scope="col">Пользователь</th><th scope="col">Роли</th><th scope="col">Регистрация (МСК)</th><th scope="col">Последний вход (МСК)</th><th scope="col">Книги</th><th scope="col">Создание книг</th><th scope="col">Сеансы</th><th scope="col">Диалоги</th><th scope="col">Состояние</th></tr></thead><tbody>"#);
    for row in &page.rows {
        write!(
            body,
            r#"<tr data-user-id="{}"><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>"#,
            row.id,
            identity(row, query),
            roles(row),
            pages::escape_html(&row.created_msk),
            pages::escape_html(row.last_login_msk.as_deref().unwrap_or("Нет данных")),
            row.books,
            creation_label(row),
            row.sessions,
            row.conversations,
            account_state(row),
        )
        .expect("String");
    }
    body.push_str("</tbody></table></div>");
    body.push_str(&pagination(page, query));
    body.push_str("</section>");
    body
}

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

pub(super) fn render_account(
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
    ] {
        let path = match key {
            "messages" => format!("/odmen/mail/users/{id}"),
            "finance" => format!("/odmen/finance/refunds/user/{id}"),
            _ => query.path(Some((id, key))),
        };
        let current = if tab == key { r#" aria-current="page""# } else { "" };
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
    if matches!(tab, "books" | "sessions") {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_search_and_legacy_detail_are_distinct() {
        let legacy = Lookup {
            q: Some("42".into()),
            ..Default::default()
        };
        assert_eq!(legacy.target(), Some(42));
        assert_eq!(legacy.tab().unwrap(), "rights");
        let list = Lookup {
            q: Some("42".into()),
            size: Some(20),
            ..Default::default()
        };
        assert_eq!(list.target(), None);
        assert_eq!(list.filters().unwrap().search, Some("42"));
    }

    #[test]
    fn account_links_retain_only_typed_local_return_state() {
        let query = Lookup {
            q: Some("A&b/#".into()),
            cursor_key: Some("name +".into()),
            cursor_id: Some(8),
            direction: Some("next".into()),
            size: Some(50),
            ..Default::default()
        };
        assert_eq!(
            query.path(Some((42, "main"))),
            "/odmen/users?q=A%26b%2F%23&size=50&cursor_key=name%20%2B&cursor_id=8&direction=next&user_id=42&tab=main"
        );
        let invalid = Lookup {
            cursor_id: Some(1),
            ..Default::default()
        };
        assert!(invalid.filters().is_err());
    }

    #[test]
    fn embedded_session_return_cannot_switch_account() {
        let query = Lookup {
            user_id: Some(42),
            tab: Some("sessions".into()),
            size: Some(50),
            ..Default::default()
        };
        assert_eq!(
            query.session_return(42).unwrap().as_deref(),
            Some("/odmen/users?size=50&user_id=42&tab=sessions")
        );
        assert!(query.session_return(43).is_err());
        assert_eq!(Lookup::default().session_return(42).unwrap(), None);
        let invalid = Lookup {
            user_id: Some(42),
            tab: Some("sessions".into()),
            book_before: Some(1),
            ..Default::default()
        };
        assert!(invalid.filters().is_err());
    }

}
