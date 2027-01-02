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
    conversation: Option<i64>,
    mail_before: Option<i64>,
    message_before: Option<i64>,
    purchase_before: Option<i64>,
    history_before: Option<String>,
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
            || self.conversation.is_some()
            || self.mail_before.is_some()
            || self.message_before.is_some()
            || self.purchase_before.is_some()
            || self.history_before.is_some()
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
            (Some(_), Some("messages")) => Ok("messages"),
            (Some(_), Some("support")) => Ok("support"),
            (Some(_), Some("finance")) => Ok("finance"),
            (Some(_), Some("history")) => Ok("history"),
            _ => Err(StatusCode::BAD_REQUEST),
        }
    }

    pub(super) fn filters(&self) -> Result<UserFilters<'_>, StatusCode> {
        if (self.book_before.is_some() || self.book_after.is_some()) && self.tab()? != "books" {
            return Err(StatusCode::BAD_REQUEST);
        }
        self.book_cursors()?;
        self.purchase_cursor()?;
        self.history_cursor()?;
        if self.conversation.is_some()
            || self.mail_before.is_some()
            || self.message_before.is_some()
        {
            if self.tab()? != "messages"
                || self.conversation.is_some_and(|id| id <= 0)
                || self.mail_before.is_some_and(|id| id <= 0)
                || self.message_before.is_some_and(|id| id <= 0)
                || (self.message_before.is_some() && self.conversation.is_none())
            {
                return Err(StatusCode::BAD_REQUEST);
            }
        }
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

    pub(super) fn purchase_cursor(&self) -> Result<Option<i64>, StatusCode> {
        if self.purchase_before.is_some()
            && (self.tab()? != "finance" || self.purchase_before.is_some_and(|id| id <= 0))
        {
            return Err(StatusCode::BAD_REQUEST);
        }
        Ok(self.purchase_before)
    }

    pub(super) fn finance_path(&self, user: i64, before: Option<i64>) -> String {
        let mut path = self.path(Some((user, "finance")));
        if let Some(id) = before {
            write!(path, "&purchase_before={id}").expect("purchase cursor");
        }
        path
    }

    pub(super) fn history_cursor(
        &self,
    ) -> Result<Option<tor_accounts::repositories::admin_account_history::HistoryCursor>, StatusCode> {
        let Some(value) = self.history_before.as_deref() else {
            return Ok(None);
        };
        if self.tab()? != "history" || value.len() > 64 {
            return Err(StatusCode::BAD_REQUEST);
        }
        let mut parts = value.split('.');
        let invalid = StatusCode::BAD_REQUEST;
        let cursor = tor_accounts::repositories::admin_account_history::HistoryCursor {
            micros: parts.next().ok_or(invalid)?.parse().map_err(|_| invalid)?,
            kind: parts.next().ok_or(invalid)?.parse().map_err(|_| invalid)?,
            id: parts.next().ok_or(invalid)?.parse().map_err(|_| invalid)?,
        };
        if parts.next().is_some() || !cursor.valid() {
            return Err(invalid);
        }
        Ok(Some(cursor))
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
        let field = if backwards {
            "book_after"
        } else {
            "book_before"
        };
        format!("{}&{field}={cursor}", self.path(Some((user, "books"))))
    }

    pub(super) fn mail_selection(&self) -> (Option<i64>, Option<i64>, Option<i64>) {
        (self.conversation, self.mail_before, self.message_before)
    }

    pub(super) fn mail_path(
        &self,
        user: i64,
        conversation: Option<i64>,
        mail_before: Option<i64>,
        message_before: Option<i64>,
    ) -> String {
        let mut path = self.path(Some((user, "messages")));
        for (name, value) in [
            ("conversation", conversation),
            ("mail_before", mail_before),
            ("message_before", message_before),
        ] {
            if let Some(value) = value {
                write!(path, "&{name}={value}").expect("String");
            }
        }
        path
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

    pub(super) fn path(&self, target: Option<(i64, &str)>) -> String {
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

/// Decode only the existing typed user-registry query, never a URL supplied
/// by the client. Rebuild the canonical local Finance tab from validated fields.
pub(crate) fn parse_finance_return(
    raw: &str,
    expected_buyer: Option<i64>,
) -> Result<String, StatusCode> {
    let invalid = StatusCode::BAD_REQUEST;
    if raw.is_empty() || raw.len() > 3072 || raw.contains('#') {
        return Err(invalid);
    }
    let uri: axum::http::Uri = format!("{PATH}?{raw}").parse().map_err(|_| invalid)?;
    if uri.query() != Some(raw) {
        return Err(invalid);
    }
    let axum::extract::Query(query) =
        axum::extract::Query::<Lookup>::try_from_uri(&uri).map_err(|_| invalid)?;
    query.filters()?;
    let buyer = query.target().ok_or(invalid)?;
    if query.tab()? != "finance" || expected_buyer.is_some_and(|id| id != buyer) {
        return Err(invalid);
    }
    Ok(query.finance_path(buyer, query.purchase_cursor()?))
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
        r#"<section class="admin-users-workspace"><h1>Пользователи</h1><nav class="admin-users-chat-links" aria-label="Общие чаты"><a class="ui-button ui-button--ghost" href="/odmen/mail/groups">Групповые чаты</a><a class="ui-button ui-button--ghost" href="/odmen/mail/book-rooms">Книжные чаты</a></nav>{}"#,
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

#[path = "account.rs"]
mod account;

pub(super) fn render_account(
    row: &AdminUserRow,
    query: &Lookup,
    tab: &str,
    csrf: &str,
    tab_content: &str,
) -> String {
    account::render(row, query, tab, csrf, tab_content)
}

#[cfg(test)]
#[path = "registry_tests.rs"]
mod tests;
