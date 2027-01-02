//! H-04: the owner list is an operational list, not a second catalog.
use crate::pages::{escape_html, private_account_layout as layout};
use axum::response::Html;
use std::{
    collections::{HashMap, HashSet},
    fmt::Write,
};
use tor_books::repositories::postgres::book_delayed_schedule::OwnerBookCardFacts;
use tor_books::services::owned_book_list::{
    OwnedBookListSpec, OwnedBookSort, OwnedBooksPage, WorkspaceRoleFilter,
};
use tor_contracts::access::BookRole;

mod card_metrics;
mod navigation;
pub(crate) use card_metrics::OwnerCardMetrics;
use navigation::{
    owned_book_filters, owned_book_pagination, selection_list, snapshot_filters,
    snapshot_pagination,
};

pub fn index(
    page: &OwnedBooksPage,
    covers: &HashSet<u64>,
    csrf: &str,
    uploads_enabled: bool,
) -> Html<String> {
    render_index(
        page,
        covers,
        csrf,
        uploads_enabled,
        None,
        &OwnerCardMetrics::default(),
        None,
    )
}

pub(crate) struct OwnedBookNavigation<'a> {
    pub(crate) teams: Option<&'a [(i64, String)]>,
    pub(crate) roles: &'a HashMap<i64, BookRole>,
    pub(crate) bulk_ids: &'a HashSet<i64>,
    pub(crate) token: &'a str,
    pub(crate) spec: &'a OwnedBookListSpec,
    pub(crate) page: usize,
    pub(crate) total: usize,
}

impl OwnedBookNavigation<'_> {
    pub(crate) fn is_owner(&self, id: i64) -> bool {
        self.roles.get(&id) == Some(&BookRole::Owner)
    }
}

pub(crate) fn index_with_card_facts(
    page: &OwnedBooksPage,
    covers: &HashSet<u64>,
    csrf: &str,
    uploads_enabled: bool,
    navigation: Option<&OwnedBookNavigation<'_>>,
    metrics: &OwnerCardMetrics,
    total_owned: Option<i64>,
) -> Html<String> {
    render_index(
        page,
        covers,
        csrf,
        uploads_enabled,
        navigation,
        metrics,
        total_owned,
    )
}

fn render_index(
    page: &OwnedBooksPage,
    covers: &HashSet<u64>,
    csrf: &str,
    uploads_enabled: bool,
    snapshot: Option<&OwnedBookNavigation<'_>>,
    metrics: &OwnerCardMetrics,
    total_owned: Option<i64>,
) -> Html<String> {
    let mut list = String::new();
    if page.books.is_empty() {
        let message = if page.search.is_empty()
            && matches!(page.filter.as_str(), "" | "all")
            && page.before.is_none()
            && snapshot.is_none_or(|nav| !nav.spec.is_filtered())
        {
            "У вас пока нет книг"
        } else {
            "Нет подходящих книг"
        };
        write!(list, r#"<p class="author-workspace__empty">{message}</p>"#).expect("String");
    } else {
        list.push_str(r#"<ul class="author-workspace__books">"#);
        for book in &page.books {
            let role = snapshot.map_or(Some(BookRole::Owner), |nav| {
                nav.roles.get(&book.id).copied()
            });
            let owner = role == Some(BookRole::Owner);
            let (role_value, role_label) = match role {
                Some(BookRole::Owner) => ("owner", "Создатель"),
                Some(BookRole::Translator) => ("translator", "Переводчик"),
                Some(BookRole::Moderator) => ("moderator", "Модератор"),
                None => ("unknown", "Роль недоступна"),
            };
            let has_cover = u64::try_from(book.id).is_ok_and(|id| covers.contains(&id));
            let cover = if has_cover && owner {
                format!(
                    r#"<div class="book-mini-card__cover book-shimmer"><img src="/me/books/{}/cover/card.webp" alt="" loading="lazy" decoding="async" draggable="false"></div>"#,
                    book.id
                )
            } else if has_cover {
                crate::pages::book_card_parts::mini_cover(book.id, true)
            } else if !owner {
                r#"<div class="book-mini-card__cover owner-book-cover--empty" role="img" aria-label="Обложка недоступна">Обложка</div>"#.to_owned()
            } else {
                concat!(
                    r#"<div class="book-mini-card__cover owner-book-cover--empty" "#,
                    r#"role="img" aria-label="Нет обложки" title="Нет обложки">"#,
                    r#"<svg aria-hidden="true" focusable="false" viewBox="0 0 24 24" fill="none" "#,
                    r#"stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">"#,
                    r#"<path d="M12 5v15M3 4c4 0 7 1 9 3 2-2 5-3 9-3v14c-4 0-7 1-9 3-2-2-5-3-9-3z"/></svg>"#,
                    r#"<span aria-hidden="true">Обложка</span></div>"#,
                )
                .to_owned()
            };
            let cover = crate::pages::book_card_parts::owner_cover_action(
                book.id,
                &book.title,
                has_cover,
                uploads_enabled && owner,
                cover,
            );
            let info = metrics.facts.get(&book.id);
            let status = admin_status(book.id, &book.state, owner);
            let title = escape_html(&book.title);
            // Closed workspace routes still recheck live membership; blocked
            // and deleting books do not get a participant preview link.
            let heading = if owner
                || matches!(
                    book.state.as_str(),
                    "published" | "moderation" | "unpublished" | "rejected" | "hidden"
                ) {
                format!(
                    r#"<a class="author-book-link" href="/books/{}">{title}</a>"#,
                    book.id
                )
            } else {
                format!(r#"<span class="author-book-link">{title}</span>"#)
            };
            let date = card_metrics::relative_update(book.last_release_date.as_deref());
            let reading = metrics.reading.get(&book.id);
            let income = metrics.income.get(&book.id);
            let counts = card_metrics::chapter_counts(book.chapter_count, book.paid_count);
            let rating_and_thanks = card_metrics::reading_metrics(reading);
            let finance = card_metrics::bottom_metrics(reading, income, owner || income.is_some());
            let selection = snapshot.filter(|nav| owner && nav.bulk_ids.contains(&book.id)).map_or_else(String::new, |_| {
                format!(
                    r#"<input type="checkbox" class="owner-book-select" data-owner-select-id="{}" aria-label="Выбрать книгу: {}" hidden>"#,
                    book.id, escape_html(&book.title)
                )
            });
            let secondary = info
                .and_then(|v| {
                    v.alternative_title
                        .as_deref()
                        .or(Some(v.original_title.as_str()))
                })
                .filter(|value| !value.trim().is_empty() && *value != book.title)
                .map_or_else(String::new, |value| {
                    let value = escape_html(value);
                    format!(
                        r#"<div class="owner-book-secondary-title" title="{value}">{value}</div>"#
                    )
                });
            let taxonomy = info.map_or_else(String::new, |v| {
                let labels = v
                    .genres
                    .iter()
                    .chain(v.tags.iter())
                    .map(|s| escape_html(s))
                    .collect::<Vec<_>>()
                    .join(" · ");
                if labels.is_empty() {
                    String::new()
                } else {
                    format!(r#"<div class="owner-book-taxonomy" title="{labels}">{labels}</div>"#)
                }
            });
            let category = info
                .and_then(|v| category_label(&v.catalog_section))
                .map_or_else(String::new, |s| {
                    format!(r#"<span class="owner-book-chip">{s}</span>"#)
                });
            let project = info.map_or_else(String::new, |v| translation_status(&v.project_status));
            let registration = info.map_or_else(String::new, |v| {
                format!(
                    r#"<span title="Дата регистрации книги (МСК)">С {}</span>"#,
                    escape_html(&v.registered_date)
                )
            });
            let queue = queue_badge(book.id, info, owner);
            let add_actions =
                if !owner || matches!(book.state.as_str(), "deletion" | "blocked" | "unknown") {
                    String::new()
                } else {
                    format!(
                        r#"<a class="text-link" href="/me/books/{id}/chapters/new">+ Глава</a>
<a class="text-link" href="/me/books/{id}/chapters/import">Импорт</a>"#,
                        id = book.id
                    )
                };
            let gear = if owner {
                format!(
                    r#"<a class="owner-book-gear text-link" href="/me/books/{id}/settings" aria-label="Свойства книги" title="Свойства книги"><svg aria-hidden="true" focusable="false" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="3"/><path d="M12 2v3m0 14v3M2 12h3m14 0h3M5 5l2 2m10 10 2 2M5 19l2-2M17 7l2-2"/><circle cx="12" cy="12" r="7"/></svg></a>"#,
                    id = book.id
                )
            } else {
                String::new()
            };
            let stats_path = if owner {
                "stats/reading?days=7"
            } else {
                "stats"
            };
            write!(
                &mut list,
                r#"<li class="author-workspace__book" data-book-role="{role_value}" data-book-id="{id}"><div class="author-workspace__book-summary">{cover}<div class="owner-book-copy">
<div class="owner-book-heading"><div class="owner-book-titles"><h3>{heading}</h3>{secondary}</div>
<div class="owner-book-badges"><div class="owner-book-badge-line">{category}<span class="owner-book-chip">{role_label}</span>{selection}</div>{status}</div></div>
{taxonomy}
<div class="owner-book-meta">{counts}{queue}{rating_and_thanks}</div>
<div class="owner-book-quick-actions author-workspace__actions">{project}{date}<span class="owner-book-action-spacer"></span>{add_actions}
{gear}</div>
<div class="owner-book-bottom">{registration}{finance}<a class="text-link owner-book-statistics" href="/books/{id}/{stats_path}">Статистика</a></div>
</div></div></li>"#,
                id = book.id,
            )
            .expect("write String");
        }
        list.push_str("</ul>");
    }
    if let Some(nav) = snapshot.filter(|nav| !nav.bulk_ids.is_empty()) {
        list = selection_list(&list, nav, csrf);
    }
    if snapshot.is_some() {
        list.push_str(r#"<script src="/assets/owner-book-selection.js" defer></script>"#);
    }
    let filters = snapshot.map_or_else(|| owned_book_filters(page), snapshot_filters);
    let navigation = snapshot.map_or_else(|| owned_book_pagination(page), snapshot_pagination);
    let total = total_owned.map_or_else(
        || String::from(r#"<span class="text-muted"> · Число книг недоступно</span>"#),
        |count| format!(r#"<span class="text-muted owner-book-total" aria-label="Всего книг: {count}"> ({count})</span>"#),
    );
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
        .replace("<!--BOOK_TOTAL-->", &total)
        .replace("<!--BOOK_FILTERS-->", &filters)
        .replace("<!--BOOK_LIST-->", &list)
        .replace("<!--BOOK_PAGINATION-->", &navigation);
    layout(
        "Мои книги",
        "Управление вашими книгами и главами.",
        &content,
    )
}

fn category_label(value: &str) -> Option<&'static str> {
    Some(match value {
        "novels/chinese" => "Китайские",
        "novels/korean" => "Корейские",
        "novels/japanese" => "Японские",
        "novels/english" => "Английские",
        "novels/original" => "Авторские",
        "fanfic/translated" => "Фанфики",
        _ => return None,
    })
}

fn admin_status(id: i64, state: &str, can_link: bool) -> String {
    let (label, tone, link) = match state {
        "published" => return String::new(),
        "moderation" => ("На модерации", "is-warn", true),
        "rejected" => ("Отказано", "is-low", true),
        "blocked" => ("Заблокирована", "is-low", false),
        "deletion" => ("Ожидает удаления", "is-low", false),
        "unpublished" => ("Не опубликована", "is-neutral", false),
        "hidden" => ("Скрыта", "is-neutral", false),
        _ => ("Статус неизвестен", "is-neutral", false),
    };
    if link && can_link {
        format!(r#"<a class="author-book-state {tone}" href="/books/{id}#book-state">{label}</a>"#)
    } else {
        format!(r#"<span class="author-book-state {tone}">{label}</span>"#)
    }
}

fn translation_status(value: &str) -> String {
    let (label, tone) = match value {
        "ongoing" => ("В процессе", "is-ok"),
        "completed" => ("Завершён", "is-done"),
        "paused" => ("Приостановлен", "is-warn"),
        "abandoned" => ("Заброшен", "is-low"),
        // The legacy planned value is not a new agreed translation state.
        _ => return String::new(),
    };
    format!(r#"<span class="owner-translation-state {tone}">{label}</span>"#)
}

fn queue_badge(id: i64, facts: Option<&OwnerBookCardFacts>, can_link: bool) -> String {
    let (text, tone, hint) = match facts {
        None => ("—".to_owned(), "is-neutral", "Данные очереди недоступны".to_owned()),
        Some(v) if !v.enabled => (v.waiting.to_string(), "is-neutral", "Расписание выключено; показано число ожидающих глав".to_owned()),
        Some(v) if v.blocked => (v.waiting.to_string(), "is-neutral", "Расчёт сроков приостановлен".to_owned()),
        Some(v) if v.waiting == 0 => ("0".to_owned(), if v.project_status == "completed" { "is-neutral" } else { "is-low" }, "Очередь пуста".to_owned()),
        Some(v) => match (v.reserve_days, &v.next_moscow, &v.last_moscow) {
            (Some(days), Some(next), Some(last)) => (
                format!("{} / {days} дн.", v.waiting),
                if days >= 7 { "is-ok" } else if days >= 3 { "is-warn" } else { "is-low" },
                format!("Ближайший: {next} МСК; последний: {last} МСК. Расчёт при готовности глав, календарные дни."),
            ),
            _ => (v.waiting.to_string(), "is-neutral", "Расчётные даты пока недоступны".to_owned()),
        }
    };
    let hint = escape_html(&hint);
    let tag = if can_link { "a" } else { "span" };
    let href = if can_link {
        format!(r#" href="/me/books/{id}/settings/delayed-publication""#)
    } else {
        String::new()
    };
    format!(
        r#"<{tag} class="owner-book-queue {tone}"{href} title="{hint}" aria-label="Очередь: {text}. {hint}"><svg aria-hidden="true" focusable="false" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><circle cx="12" cy="12" r="9"/><path d="M12 7v5l3 2"/></svg>{text}</{tag}>"#
    )
}

#[cfg(test)]
mod tests;
