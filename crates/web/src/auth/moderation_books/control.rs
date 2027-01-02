//! Administrator-only registry presentation. Standalone moderator UI and
//! existing decision endpoints remain unchanged.
use crate::pages;
use pages::admin_shell::queue_card;
use serde::Deserialize;
use std::fmt::Write as _;
use tor_accounts::repositories::{
    moderation_books::ModerationBooksError,
    moderation_control::{ControlBook, ControlFilters, ControlPage},
};

const PATH: &str = "/moderation/books/control";
const STATUSES: [(&str, &str); 4] = [
    ("active", "Активна"),
    ("hidden", "Скрыта"),
    ("pending_moderation", "На модерации"),
    ("blocked", "Заблокирована"),
];

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ControlQuery {
    pub before: Option<i64>,
    after: Option<i64>,
    q: Option<String>,
    status: Option<String>,
    hold: Option<String>,
    level: Option<String>,
    sort: Option<String>,
    size: Option<i64>,
    // Accepted by the old control URL, but it never affected the registry.
    #[serde(rename = "wait")]
    _wait: Option<String>,
}

fn present(value: &Option<String>) -> Option<&str> {
    value.as_deref().filter(|s| !s.is_empty())
}

impl ControlQuery {
    pub(super) fn filters(&self) -> Result<ControlFilters<'_>, ModerationBooksError> {
        let hold = match present(&self.hold) {
            None => None,
            Some("yes") => Some(true),
            Some("no") => Some(false),
            _ => return Err(ModerationBooksError::Invalid),
        };
        let oldest_first = match present(&self.sort) {
            None | Some("newest") => false,
            Some("oldest") => true,
            _ => return Err(ModerationBooksError::Invalid),
        };
        let filters = ControlFilters {
            before: self.before,
            after: self.after,
            search: present(&self.q),
            status: present(&self.status),
            hold,
            level: present(&self.level),
            oldest_first,
            size: self.size.unwrap_or(20),
        };
        filters.validate()?;
        Ok(filters)
    }

    /// Serialize only known filter fields, not a client-provided redirect URL.
    fn query_string(&self, default_size: bool) -> String {
        let mut fields = Vec::new();
        for (name, value) in [
            ("q", self.q.as_deref()),
            ("status", self.status.as_deref()),
            ("hold", self.hold.as_deref()),
            ("level", self.level.as_deref()),
            ("sort", self.sort.as_deref()),
        ] {
            if let Some(value) = value.filter(|value| !value.is_empty()) {
                fields.push(format!("{name}={}", encode_query_value(value)));
            }
        }
        for (name, value) in [
            ("before", self.before),
            ("after", self.after),
            ("size", self.size.or(default_size.then_some(20))),
        ] {
            if let Some(value) = value {
                fields.push(format!("{name}={value}"));
            }
        }
        fields.join("&")
    }

    pub(super) fn return_path(&self, book: i64) -> Result<String, ModerationBooksError> {
        self.filters()?;
        let query = self.query_string(false);
        if query.is_empty() {
            Ok(PATH.to_owned())
        } else {
            Ok(format!("{PATH}?{query}#control-book-{book}"))
        }
    }

    fn retained_fields(&self) -> String {
        let mut html = String::new();
        for (name, value) in [
            ("q", self.q.as_deref()),
            ("status", self.status.as_deref()),
            ("hold", self.hold.as_deref()),
            ("level", self.level.as_deref()),
            ("sort", self.sort.as_deref()),
        ] {
            if let Some(value) = value {
                write!(
                    html,
                    r#"<input type="hidden" name="{name}" value="{}">"#,
                    pages::escape_html(value)
                )
                .expect("String");
            }
        }
        write!(
            html,
            r#"<input type="hidden" name="size" value="{}">"#,
            self.size.unwrap_or(20)
        )
        .expect("String");
        html
    }
}

fn encode_query_value(value: &str) -> String {
    let mut encoded = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            encoded.push(char::from(byte));
        } else {
            write!(encoded, "%{byte:02X}").expect("String");
        }
    }
    encoded
}

fn status_label(status: &str) -> &str {
    STATUSES
        .iter()
        .find(|(value, _)| *value == status)
        .map_or("Неизвестно", |(_, label)| *label)
}

fn options(values: &[(&str, &str)], current: &str) -> String {
    let mut html = String::new();
    for &(value, label) in values {
        let selected = if value == current { " selected" } else { "" };
        write!(
            html,
            r#"<option value="{value}"{selected}>{label}</option>"#
        )
        .expect("String");
    }
    html
}

fn filter_select(label: &str, name: &str, values: &[(&str, &str)], current: &str) -> String {
    let choices = options(values, current);
    format!(
        r#"<div class="admin-report-field"><label for="control-{name}">{label}</label>
           <select class="ui-select" id="control-{name}" name="{name}">{choices}</select></div>"#
    )
}

fn filters_markup(query: &ControlQuery) -> String {
    let search = pages::escape_html(query.q.as_deref().unwrap_or(""));
    let status = filter_select(
        "Видимость",
        "status",
        &[
            ("", "Все состояния"),
            STATUSES[0],
            STATUSES[1],
            STATUSES[2],
            STATUSES[3],
        ],
        query.status.as_deref().unwrap_or(""),
    );
    let hold = filter_select(
        "Удержание",
        "hold",
        &[
            ("", "Все"),
            ("yes", "Удерживается"),
            ("no", "Без удержания"),
        ],
        query.hold.as_deref().unwrap_or(""),
    );
    let level = filter_select(
        "Возраст",
        "level",
        &[
            ("", "Все категории"),
            ("basic", "Без ограничений"),
            ("adult", "18+"),
            ("pro_adult", "21+"),
            ("legacy", "Не указан"),
        ],
        query.level.as_deref().unwrap_or(""),
    );
    let sort = filter_select(
        "Порядок",
        "sort",
        &[("newest", "Сначала новые"), ("oldest", "Сначала старые")],
        query
            .sort
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or("newest"),
    );
    let size = filter_select(
        "На странице",
        "size",
        &[("20", "20"), ("50", "50"), ("100", "100")],
        &query.size.unwrap_or(20).to_string(),
    );
    format!(
        r#"<form method="get" action="{PATH}" class="admin-report-filters">
        <div class="admin-report-field"><label for="control-search">Книга или владелец</label>
        <input class="ui-input" id="control-search" name="q" maxlength="120" value="{search}" placeholder="Название, ник или ID"></div>
        {status}{hold}{level}{sort}{size}<button class="ui-button" type="submit">Найти</button>
        <a class="ui-button ui-button--ghost" href="{PATH}">Сбросить</a></form>"#
    )
}

fn visibility_form(row: &ControlBook, token: &str, action_query: &str) -> String {
    let id = row.id;
    if row.visibility_status == "pending_moderation" && row.registration_requires_review {
        return r#"<p class="admin-control-card__registration">Статус регистрации меняется в <a href="/moderation/books/registrations">очереди регистрации</a>.</p>"#.to_owned();
    }
    let choices: Vec<_> = STATUSES
        .into_iter()
        .filter(|(value, _)| {
            *value != row.visibility_status
                && (*value != "active"
                    || !row.registration_requires_review
                    || row.registration_approved)
        })
        .collect();
    let choices = options(&choices, "");
    let status = pages::escape_html(&row.visibility_status);
    let revision = row.visibility_status_revision;
    format!(
        r#"<details class="admin-control-card__decision"><summary class="ui-button">Изменить видимость</summary>
        <form class="admin-form" method="post" action="/moderation/books/{id}/visibility?{action_query}">
        <input type="hidden" name="csrf_token" value="{token}">
        <input type="hidden" name="expected_status" value="{status}">
        <input type="hidden" name="expected_revision" value="{revision}">
        <label for="control-status-{id}">Новое состояние</label>
        <select class="ui-select" name="new_status" id="control-status-{id}" required>
        <option value="" selected disabled>Выберите состояние</option>{choices}</select>
        <label for="control-visibility-reason-{id}">Причина (обязательна при ограничении)</label>
        <textarea class="ui-textarea" id="control-visibility-reason-{id}" name="reason" maxlength="2000" rows="2"></textarea>
        <label class="moderation-control__confirm"><input type="checkbox" name="confirmed" value="yes" required><span>Подтверждаю изменение видимости</span></label>
        <button class="ui-button" type="submit">Сохранить</button></form></details>"#
    )
}

fn hold_form(row: &ControlBook, token: &str, action_query: &str) -> String {
    let id = row.id;
    let held = row.admin_hold;
    let next = !held;
    let action = if held {
        "Снять удержание"
    } else {
        "Удержать"
    };
    let consequence = if held {
        "Другие ограничения книги останутся действовать."
    } else {
        "Удержание ограничивает публичный доступ, не изменяя авторскую публикацию."
    };
    let required = if next { " required" } else { "" };
    let reason_label = if next {
        "Причина удержания"
    } else {
        "Причина снятия (необязательно)"
    };
    format!(
        r#"<details class="admin-control-card__decision"><summary class="ui-button ui-button--ghost">{action}</summary>
        <form class="admin-form" method="post" action="/moderation/books/{id}/hold?{action_query}">
        <input type="hidden" name="csrf_token" value="{token}">
        <input type="hidden" name="expected_hold" value="{held}">
        <input type="hidden" name="new_hold" value="{next}">
        <p>{consequence}</p><label for="control-hold-reason-{id}">{reason_label}</label>
        <textarea class="ui-textarea" id="control-hold-reason-{id}" name="reason" maxlength="2000" rows="2"{required}></textarea>
        <button class="ui-button ui-button--ghost" type="submit">Подтвердить</button>
        </form></details>"#
    )
}

fn card(row: &ControlBook, token: &str, preview_available: bool, action_query: &str) -> String {
    let id = row.id;
    let title = pages::escape_html(&row.title);
    let title = if row.lifecycle_status != "ordinary_deleted" {
        format!(r#"<a href="/books/{id}">{title}</a>"#)
    } else {
        title
    };
    let publication = match row.visibility.as_str() {
        "public" => "Опубликована автором",
        "draft" => "Черновик автора",
        _ => "Неизвестно",
    };
    let status = status_label(&row.visibility_status);
    let hold = if row.admin_hold {
        "Удерживается"
    } else {
        "Без удержания"
    };
    let age = queue_card::age_label(row.access_level.as_deref());
    let owner = queue_card::identity_link(
        row.owner_user_id,
        Some((row.owner_exists, row.owner_name.as_deref())),
    );
    let reviewer = if row.approved_by_user_id.is_some() {
        format!(
            "Регистрацию одобрил: {}",
            queue_card::identity_link(
                row.approved_by_user_id,
                Some((row.reviewer_exists, row.approved_by_name.as_deref())),
            )
        )
    } else {
        "Решение о регистрации не установлено".to_owned()
    };
    let src = row
        .approved_cover_revision
        .filter(|_| preview_available)
        .map(|slot| {
            format!(
                "/odmen/moderation/cover-preview/control/{id}/{}/{slot}",
                row.visibility_status_revision
            )
        });
    let cover = queue_card::cover_preview(src.as_deref(), "Обложка книги");
    let visibility_form = visibility_form(row, token, action_query);
    let hold_form = hold_form(row, token, action_query);
    format!(
        r#"<article class="admin-record admin-control-card" id="control-book-{id}">
        <div class="admin-queue-card__body"><div class="admin-queue-card__media">{cover}<div>
        <h2>{title}</h2><p>Книга #{id} · {age}</p><p>Владелец: {owner}</p>
        <p>{publication} · Видимость: {status} · {hold}</p><p>{reviewer}</p>
        <nav class="admin-control-card__links" aria-label="История книги">
        <a href="/moderation/books/{id}/registration-history">Регистрация</a>
        <a href="/moderation/books/{id}/history">Все решения</a>
        <a href="/moderation/books/{id}/cover-history">Обложки</a></nav></div></div></div>
        <div class="admin-control-card__actions">{visibility_form}{hold_form}</div></article>"#
    )
}

fn pagination(page: &ControlPage, query: &ControlQuery) -> String {
    let fields = query.retained_fields();
    let mut html = String::new();
    for (enabled, row, name, label) in [
        (
            page.has_previous,
            page.rows.first(),
            "after",
            "Предыдущая страница",
        ),
        (
            page.has_next,
            page.rows.last(),
            "before",
            "Следующая страница",
        ),
    ] {
        if enabled && let Some(row) = row {
            write!(
                html,
                r#"<form method="get" action="{PATH}">{fields}<input type="hidden" name="{name}" value="{}">
                <button class="ui-button ui-button--ghost" type="submit">{label}</button></form>"#,
                row.id
            )
            .expect("String");
        }
    }
    if html.is_empty() {
        html
    } else {
        format!(r#"<div class="admin-control-card__pagination">{html}</div>"#)
    }
}

pub(super) fn render(
    page: &ControlPage,
    query: &ControlQuery,
    csrf: &str,
    preview_available: bool,
) -> String {
    let token = pages::escape_html(csrf);
    let filters = filters_markup(query);
    let action_query = pages::escape_html(&query.query_string(true));
    let list = if page.rows.is_empty() {
        r#"<p class="admin-report-empty">Книги не найдены.</p>"#.to_owned()
    } else {
        page.rows
            .iter()
            .map(|row| card(row, &token, preview_available, &action_query))
            .collect::<String>()
    };
    let pagination = pagination(page, query);
    format!(
        r#"<section class="me-page moderation-workspace moderation-control"><div class="container">
        <h1>Контроль книг</h1>{filters}{list}{pagination}</div></section>"#
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn return_path_is_local_and_preserves_filters_and_cursor() {
        let query = ControlQuery {
            q: Some("а&b/#".to_owned()),
            status: Some("hidden".to_owned()),
            hold: Some("yes".to_owned()),
            before: Some(81),
            size: Some(50),
            ..ControlQuery::default()
        };
        assert_eq!(
            query.return_path(42).unwrap(),
            "/moderation/books/control?q=%D0%B0%26b%2F%23&status=hidden&hold=yes&before=81&size=50#control-book-42"
        );
        assert_eq!(ControlQuery::default().return_path(42).unwrap(), PATH);
        let invalid = ControlQuery {
            size: Some(101),
            ..ControlQuery::default()
        };
        assert!(invalid.return_path(42).is_err());
    }

    #[test]
    fn search_cannot_inject_redirect_or_new_query_fields() {
        let query = ControlQuery {
            q: Some("//evil.invalid\r\n&size=999".to_owned()),
            ..ControlQuery::default()
        };
        assert_eq!(
            query.return_path(12).unwrap(),
            "/moderation/books/control?q=%2F%2Fevil.invalid%0D%0A%26size%3D999#control-book-12"
        );
        let invalid = ControlQuery {
            before: Some(1),
            after: Some(2),
            ..ControlQuery::default()
        };
        assert!(invalid.return_path(12).is_err());
    }
}
