//! H-04: the owner list is an operational list, not a second catalog.
use crate::pages::{escape_html, private_account_layout as layout};
use axum::response::Html;
use std::{collections::HashSet, fmt::Write};
use tor_books::services::owned_book_list::{OwnedBookListSpec, OwnedBookSort, OwnedBooksPage};
use tor_commerce::domain::layers::OwnedLayerSummary;

pub fn index(
    page: &OwnedBooksPage,
    covers: &HashSet<u64>,
    csrf: &str,
    uploads_enabled: bool,
) -> Html<String> {
    render_index(page, covers, None, csrf, uploads_enabled, None)
}

pub fn index_with_layers(
    page: &OwnedBooksPage,
    covers: &HashSet<u64>,
    layers: &[OwnedLayerSummary],
    csrf: &str,
    uploads_enabled: bool,
) -> Html<String> {
    render_index(page, covers, Some(layers), csrf, uploads_enabled, None)
}

pub(crate) struct OwnedBookNavigation<'a> {
    pub(crate) token: &'a str,
    pub(crate) spec: &'a OwnedBookListSpec,
    pub(crate) page: usize,
    pub(crate) total: usize,
}

pub(crate) fn index_snapshot(
    page: &OwnedBooksPage,
    covers: &HashSet<u64>,
    layers: Option<&[OwnedLayerSummary]>,
    csrf: &str,
    uploads_enabled: bool,
    navigation: &OwnedBookNavigation<'_>,
) -> Html<String> {
    render_index(
        page,
        covers,
        layers,
        csrf,
        uploads_enabled,
        Some(navigation),
    )
}

fn render_index(
    page: &OwnedBooksPage,
    covers: &HashSet<u64>,
    layers: Option<&[OwnedLayerSummary]>,
    csrf: &str,
    uploads_enabled: bool,
    snapshot: Option<&OwnedBookNavigation<'_>>,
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
            let workspace = format!("/books/{}", book.id);
            let status_html = match book.state.as_str() {
                "published" => String::new(),
                "moderation" | "rejected" => format!(
                    r#"<a class="author-book-state is-draft" href="/books/{}#book-state">{status}</a>"#,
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
            let selection = snapshot.map_or_else(String::new, |_| {
                format!(
                    r#"<input type="checkbox" class="owner-book-select" data-owner-select-id="{}" aria-label="Выбрать книгу: {}" hidden>"#,
                    book.id,
                    escape_html(&book.title)
                )
            });
            write!(
                &mut list,
                r#"<li class="author-workspace__book"><div class="author-workspace__book-summary">{cover}<div class="owner-book-copy">
<div class="owner-book-heading"><h3><a class="author-book-link" href="{workspace}">{title}</a></h3>{status_html}{selection}</div>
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
    if let Some(nav) = snapshot.filter(|nav| nav.total > 0) {
        list = selection_list(&list, nav, csrf);
    }
    let filters = snapshot.map_or_else(|| owned_book_filters(page), snapshot_filters);
    let navigation = snapshot.map_or_else(|| owned_book_pagination(page), snapshot_pagination);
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

fn option(value: &str, label: &str, selected: bool) -> String {
    let selected = if selected { " selected" } else { "" };
    format!(r#"<option value="{value}"{selected}>{label}</option>"#)
}

fn snapshot_filters(nav: &OwnedBookNavigation<'_>) -> String {
    let spec = nav.spec;
    let filters = [
        ("all", "Все"),
        ("moderation", "На модерации"),
        ("unpublished", "Не опубликованы"),
    ]
    .into_iter()
    .map(|(value, label)| option(value, label, spec.filter == value))
    .collect::<String>();
    let sorts = [
        (OwnedBookSort::Registered, "По регистрации"),
        (OwnedBookSort::Title, "По названию"),
        (OwnedBookSort::Chapters, "По числу глав"),
        (OwnedBookSort::Release, "По последнему выпуску"),
    ]
    .into_iter()
    .map(|(sort, label)| option(sort.as_str(), label, spec.sort == sort))
    .collect::<String>();
    let directions = option("desc", "По убыванию", spec.descending)
        + &option("asc", "По возрастанию", !spec.descending);
    let sizes = [25, 50, 100]
        .into_iter()
        .map(|size| option(&size.to_string(), &size.to_string(), spec.page_size == size))
        .collect::<String>();
    format!(
        r#"<form class="owner-book-filters" method="get" action="/me/books" aria-label="Поиск и фильтры">
<input type="hidden" name="refresh" value="1">
<input type="search" name="q" value="{}" maxlength="160" placeholder="Название или ID" aria-label="Название или ID">
<select name="status" aria-label="Состояние книги">{filters}</select>
<select name="sort" aria-label="Сортировка книг">{sorts}</select>
<select name="direction" aria-label="Направление сортировки">{directions}</select>
<select name="page_size" aria-label="Книг на странице">{sizes}</select>
<button class="ui-button ui-button--ghost" type="submit">Обновить список</button></form>
<p class="owner-book-count">Найдено: {}</p>"#,
        escape_html(&spec.search),
        nav.total
    )
}

fn snapshot_pagination(nav: &OwnedBookNavigation<'_>) -> String {
    let pages = nav.total.div_ceil(usize::from(nav.spec.page_size)).max(1);
    if pages == 1 {
        return String::new();
    }
    let mut html = format!(
        r#"<nav class="owner-book-pagination" aria-label="Страницы книг"><form method="get" action="/me/books"><input type="hidden" name="snapshot" value="{}">"#,
        escape_html(nav.token)
    );
    let mut previous = 0;
    for page in [1, pages]
        .into_iter()
        .chain(nav.page.saturating_sub(2).max(1)..=nav.page.saturating_add(2).min(pages))
        .collect::<std::collections::BTreeSet<_>>()
    {
        if page > previous + 1 {
            html.push_str("<span aria-hidden=\"true\">…</span>");
        }
        if page == nav.page {
            write!(
                html,
                r#"<span class="ui-button" aria-current="page">{page}</span>"#
            )
            .expect("String");
        } else {
            write!(
                html,
                r#"<button class="ui-button ui-button--ghost" type="submit" name="page" value="{page}" aria-label="Страница {page}">{page}</button>"#
            )
            .expect("String");
        }
        previous = page;
    }
    html.push_str("</form></nav>");
    html
}

/// Only a frozen list has meaningful "all results" selection semantics.
/// Without JS all ordinary links and forms stay available.
fn selection_list(list: &str, nav: &OwnedBookNavigation<'_>, csrf: &str) -> String {
    format!(
        r#"<div data-owner-selection data-snapshot="{}" data-total="{}">
<div class="owner-selection-controls" data-owner-selection-controls hidden>
<label><input type="checkbox" data-owner-select-page> Выбрать страницу</label>
<button type="button" class="ui-button ui-button--ghost" data-owner-select-all>Выбрать все найденные книги</button>
</div>
{list}
<div class="owner-selection-bar" data-owner-selection-bar hidden>
<span data-owner-selected-count role="status" aria-live="polite"></span>
<form class="owner-schedule-bulk" method="post" action="/me/books/bulk-schedule" data-owner-bulk>
<input type="hidden" name="csrf_token" value="{}"><input type="hidden" name="action" value="preview">
<input type="hidden" name="snapshot" value="{}"><input type="hidden" name="mode"><input type="hidden" name="ids">
<label>Расписание <select name="enabled"><option value="1">Включить</option><option value="0">Выключить</option><option value="cadence">Изменить параметры</option></select></label>
<div data-owner-cadence hidden>
<label>Каждые (дней) <input class="ui-input" type="number" name="interval_days" min="1" max="3650" step="1" disabled required></label>
<label>Время (МСК) <input class="ui-input" type="text" name="publication_times" placeholder="06:00, 18:00" maxlength="700" disabled required></label>
<span class="text-muted">От 1 до 100 времён по возрастанию; повторы допустимы.</span>
</div>
<button class="ui-button" type="submit">Предпросмотр</button></form>
<form method="post" action="/me/books/bulk-team" data-owner-team>
<input type="hidden" name="csrf_token" value="{}"><input type="hidden" name="action" value="choose">
<input type="hidden" name="snapshot" value="{}"><input type="hidden" name="mode"><input type="hidden" name="ids">
<button class="ui-button ui-button--ghost" type="submit">Изменить команду</button></form>
<form method="post" action="/me/books/bulk-opening" data-owner-opening>
<input type="hidden" name="csrf_token" value="{}"><input type="hidden" name="action" value="choose">
<input type="hidden" name="snapshot" value="{}"><input type="hidden" name="mode"><input type="hidden" name="ids">
<button class="ui-button ui-button--ghost" type="submit">Автооткрытие</button></form>
<button type="button" class="ui-button ui-button--ghost" data-owner-clear>Снять выделение</button>
</div>
</div><script src="/assets/owner-book-selection.js" defer></script>"#,
        escape_html(nav.token),
        nav.total,
        escape_html(csrf),
        escape_html(nav.token),
        escape_html(csrf),
        escape_html(nav.token),
        escape_html(csrf),
        escape_html(nav.token),
    )
}
