//! Exact-owner metadata table inside the administrative account card.
use super::registry::Lookup;
use crate::pages;
use std::fmt::Write as _;
use tor_accounts::repositories::admin_users::AdminOwnedBooksPage;

pub(super) fn render(page: &AdminOwnedBooksPage, query: &Lookup, target: i64) -> String {
    let mut body = String::from(r#"<section class="admin-user-books"><h2>Книги владельца</h2>"#);
    if page.rows.is_empty() {
        body.push_str("<p>Книг на этой странице нет.</p>");
    } else {
        body.push_str(r#"<div class="admin-users-table-wrap" tabindex="0" role="region" aria-label="Книги владельца"><table class="admin-users-table"><thead><tr><th>Название</th><th>Публикация</th><th>Видимость</th><th>Удержание</th><th>Удаление</th></tr></thead><tbody>"#);
        for row in &page.rows {
            let title = pages::escape_html(&row.title);
            let publication = match row.visibility.as_str() {
                "public" => "Опубликована",
                "draft" => "Черновик",
                _ => "Неизвестно",
            };
            let visibility = match row.visibility_status.as_str() {
                "active" => "Активна",
                "hidden" => "Скрыта",
                "blocked" => "Заблокирована",
                "pending_moderation" => "Ожидает модерации",
                _ => "Неизвестно",
            };
            let hold = if row.admin_hold { "Да" } else { "Нет" };
            let deletion = match row.lifecycle_status.as_str() {
                "pending_deletion" => "Ожидает удаления",
                "in_progress" | "completed" | "abandoned" | "on_hiatus" => "Нет заявки",
                _ => "Неизвестно",
            };
            let id = row.id;
            write!(
                body,
                r#"<tr data-owned-book-id="{id}"><td><a href="/books/{id}">{title}</a> (#{id})</td><td>{publication}</td><td>{visibility}</td><td>{hold}</td><td>{deletion}</td></tr>"#
            )
            .expect("String");
        }
        body.push_str("</tbody></table></div>");
    }
    body.push_str(r#"<div class="admin-control-card__pagination">"#);
    for (enabled, row, backwards, label) in [
        (
            page.has_previous,
            page.rows.first(),
            true,
            "Предыдущая страница",
        ),
        (page.has_next, page.rows.last(), false, "Следующая страница"),
    ] {
        if enabled && let Some(row) = row {
            let path = pages::escape_html(&query.book_path(target, row.id, backwards));
            write!(
                body,
                r#"<a class="ui-button ui-button--ghost" href="{path}">{label}</a>"#
            )
            .expect("String");
        }
    }
    body.push_str("</div></section>");
    body
}
