//! H-04: the owner list is an operational list, not a second catalog.
use crate::pages::{escape_html, private_account_layout as layout};
use axum::response::Html;
use std::{collections::HashSet, fmt::Write};
use tor_books::services::owned_book_list::OwnedBooksPage;
use tor_commerce::domain::layers::OwnedLayerSummary;

pub fn index(
    page: &OwnedBooksPage,
    covers: &HashSet<u64>,
    csrf: &str,
    uploads_enabled: bool,
) -> Html<String> {
    render_index(page, covers, None, csrf, uploads_enabled)
}

pub fn index_with_layers(
    page: &OwnedBooksPage,
    covers: &HashSet<u64>,
    layers: &[OwnedLayerSummary],
    csrf: &str,
    uploads_enabled: bool,
) -> Html<String> {
    render_index(page, covers, Some(layers), csrf, uploads_enabled)
}

fn render_index(
    page: &OwnedBooksPage,
    covers: &HashSet<u64>,
    layers: Option<&[OwnedLayerSummary]>,
    csrf: &str,
    uploads_enabled: bool,
) -> Html<String> {
    let mut list = String::new();
    if page.books.is_empty() {
        let message = if page.search.is_empty()
            && matches!(page.filter.as_str(), "" | "all")
            && page.before.is_none()
        {
            "У вас пока нет книг"
        } else {
            "Нет подходящих книг"
        };
        write!(list, r#"<p class="author-workspace__empty">{message}</p>"#).expect("String");
    } else {
        list.push_str(r#"<ul class="author-workspace__books">"#);
        for book in &page.books {
            let has_cover = u64::try_from(book.id).is_ok_and(|id| covers.contains(&id));
            let cover = if has_cover {
                format!(
                    r#"<div class="book-mini-card__cover book-shimmer"><img src="/me/books/{}/cover/card.webp" alt="" loading="lazy" decoding="async" draggable="false"></div>"#,
                    book.id
                )
            } else {
                concat!(
                    r#"<div class="book-mini-card__cover owner-book-cover--empty" "#,
                    r#"role="img" aria-label="Нет обложки" title="Нет обложки">"#,
                    r#"<svg aria-hidden="true" focusable="false" viewBox="0 0 24 24" fill="none" "#,
                    r#"stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">"#,
                    r#"<path d="M4 19V5a2 2 0 0 1 2-2h14v18H6a2 2 0 0 1 0-4h14"/>"#,
                    r#"<path d="M8 7h8"/></svg></div>"#,
                )
                .to_owned()
            };
            let cover = crate::pages::book_card_parts::owner_cover_action(
                book.id,
                &book.title,
                has_cover,
                uploads_enabled,
                cover,
            );
            let status = match book.state.as_str() {
                "published" => "",
                "moderation" => "На модерации",
                "unpublished" => "Не опубликована",
                "rejected" => "Отказано",
                "blocked" => "Заблокирована",
                "hidden" => "Скрыта",
                "deletion" => "Ожидает удаления",
                _ => "Статус неизвестен",
            };
            let workspace = if book.state == "published" {
                format!("/books/{}", book.id)
            } else {
                format!("/me/books/{}", book.id)
            };
            let status_html = match book.state.as_str() {
                "published" => String::new(),
                "moderation" | "rejected" => format!(
                    r#"<a class="author-book-state is-draft" href="/me/books/{}/registration-status">{status}</a>"#,
                    book.id
                ),
                _ => format!(r#"<span class="author-book-state is-draft">{status}</span>"#),
            };
            let date = book.last_release_date.as_ref().map_or_else(String::new, |date| {
                format!(
                    r#"<span class="owner-book-date" title="Последний выпуск главы (UTC)">{}</span>"#,
                    escape_html(date)
                )
            });
            write!(
                &mut list,
                r#"<li class="author-workspace__book"><div class="author-workspace__book-summary">{cover}<div class="owner-book-copy">
<div class="owner-book-heading"><h3><a class="author-book-link" href="{workspace}">{title}</a></h3>{status_html}</div>
<div class="owner-book-meta"><span>Глав: {total} · платных: {paid}</span>{date}</div>
<div class="owner-book-bottom"><div class="owner-book-quick-actions author-workspace__actions">
<a class="text-link" href="/me/books/{id}/chapters/new">+ Глава</a>
<a class="text-link" href="/me/books/{id}/chapters/import">Импорт</a>
<a class="text-link" href="/me/books/{id}/settings">Свойства</a>
<a class="text-link" href="/books/{id}/stats/reading?days=7">Статистика</a>
</div><details class="author-workspace__more"><summary aria-label="Другие действия">Ещё</summary>
<div class="author-workspace__actions owner-book-secondary-actions">
<a class="text-link" href="/me/books/{id}/settings/delayed-publication">Расписание публикации</a>
<a class="text-link" href="/me/books/{id}/recommendations">Рекомендации</a>
<a class="text-link" href="/me/stats/continuations">Статистика продолжений</a>
<a class="text-link owner-book-delete" href="/me/books/{id}/settings/delete">Удаление книги</a>
</div></details></div></div></div></li>"#,
                id = book.id,
                title = escape_html(&book.title),
                total = book.chapter_count,
                paid = book.paid_count,
            )
            .expect("write String");
        }
        list.push_str("</ul>");
    }
    let filters = owned_book_filters(page);
    let navigation = owned_book_pagination(page);
    let layer_section = layers.map_or_else(String::new, |owned| {
        let mut section = String::from(
            "<section class=\"author-workspace__layers\" aria-labelledby=\"my-layers-heading\">\
             <h2 id=\"my-layers-heading\">Мои пакеты книг</h2>",
        );
        section.push_str(
            "<p><a class=\"button\" href=\"/me/layers/new\">Создать пакет</a> <a class=\"text-link\" href=\"/me/layers\">Все мои пакеты</a></p>",
        );
        if owned.is_empty() {
            section.push_str("<p class=\"empty-state\">Пакетов пока нет.</p>");
        } else {
            section.push_str("<ul class=\"author-book-list\">");
            for layer in owned {
                write!(
                    section,
                    "<li><a class=\"author-book-link\" href=\"/me/layers/{}/books\">{} — настроить пакет</a></li>",
                    layer.layer_id,
                    escape_html(&layer.title)
                )
                .expect("write String");
            }
            section.push_str("</ul>");
            if owned.len() == 100 {
                section.push_str("<p>Показаны последние 100 пакетов.</p>");
            }
        }
        section.push_str("</section>");
        section
    });
    let content = include_str!("../../templates/author_books.html")
        .replace(
            "<!--ACCOUNT_NAVIGATION-->",
            &crate::pages::account_navigation("/me/books", csrf),
        )
        .replace(
            "<!--CREATE_BOOK_ACTION-->",
            if crate::header_nav::can_create_books() {
                r#"<a class="ui-button" href="/me/books/new">Создать книгу</a>"#
            } else {
                ""
            },
        )
        .replace("<!--BOOK_FILTERS-->", &filters)
        .replace("<!--BOOK_LIST-->", &list)
        .replace("<!--BOOK_PAGINATION-->", &navigation)
        .replace("<!--LAYER_SECTION-->", &layer_section);
    layout(
        "Мои книги",
        "Управление вашими книгами и главами.",
        &content,
    )
}

fn owned_book_filters(page: &OwnedBooksPage) -> String {
    let mut options = String::new();
    for (value, label) in [
        ("all", "Все"),
        ("moderation", "На модерации"),
        ("unpublished", "Не опубликованы"),
    ] {
        let selected = if page.filter == value {
            " selected"
        } else {
            ""
        };
        write!(
            options,
            r#"<option value="{value}"{selected}>{label}</option>"#
        )
        .expect("String");
    }
    format!(
        r#"<form class="owner-book-filters" method="get" action="/me/books" aria-label="Поиск и фильтры">
<input type="search" name="q" value="{}" maxlength="160" placeholder="Название или ID" aria-label="Название или ID">
<select name="status" aria-label="Состояние книги">{options}</select>
<button class="ui-button ui-button--ghost" type="submit">Найти</button></form>"#,
        escape_html(&page.search)
    )
}

fn owned_book_pagination(page: &OwnedBooksPage) -> String {
    if page.before.is_none() && page.next.is_none() {
        return String::new();
    }
    let mut actions = String::new();
    if page.before.is_some() {
        actions.push_str(
            r#"<button class="ui-button ui-button--ghost" type="submit">К началу</button>"#,
        );
    }
    if let Some(next) = page.next {
        write!(
            actions,
            r#"<button class="ui-button ui-button--ghost" type="submit" name="before" value="{next}">Далее</button>"#
        )
        .expect("String");
    }
    format!(
        r#"<form class="owner-book-pagination" method="get" action="/me/books" aria-label="Страницы книг">
<input type="hidden" name="q" value="{}"><input type="hidden" name="status" value="{}">{actions}</form>"#,
        escape_html(&page.search),
        escape_html(&page.filter)
    )
}
