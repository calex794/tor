//! H-04: the owner list is an operational list, not a second catalog.
use crate::pages::{escape_html, private_account_layout as layout};
use axum::response::Html;
use std::{collections::HashSet, fmt::Write};
use tor_books::repositories::postgres::book_delayed_schedule::OwnerBookCardFacts;
use tor_books::services::owned_book_list::{OwnedBookListSpec, OwnedBookSort, OwnedBooksPage};
use tor_commerce::domain::layers::OwnedLayerSummary;

mod card_metrics;
pub(crate) use card_metrics::OwnerCardMetrics;

pub fn index(
    page: &OwnedBooksPage,
    covers: &HashSet<u64>,
    csrf: &str,
    uploads_enabled: bool,
) -> Html<String> {
    render_index(page, covers, None, csrf, uploads_enabled, None, &OwnerCardMetrics::default(), None)
}

pub fn index_with_layers(
    page: &OwnedBooksPage,
    covers: &HashSet<u64>,
    layers: &[OwnedLayerSummary],
    csrf: &str,
    uploads_enabled: bool,
) -> Html<String> {
    render_index(page, covers, Some(layers), csrf, uploads_enabled, None, &OwnerCardMetrics::default(), None)
}

pub(crate) struct OwnedBookNavigation<'a> {
    pub(crate) teams: Option<&'a [(i64, String)]>,
    pub(crate) token: &'a str,
    pub(crate) spec: &'a OwnedBookListSpec,
    pub(crate) page: usize,
    pub(crate) total: usize,
}

pub(crate) fn index_with_card_facts(
    page: &OwnedBooksPage,
    covers: &HashSet<u64>,
    layers: Option<&[OwnedLayerSummary]>,
    csrf: &str,
    uploads_enabled: bool,
    navigation: Option<&OwnedBookNavigation<'_>>,
    metrics: &OwnerCardMetrics,
    total_owned: Option<i64>,
) -> Html<String> {
    render_index(page, covers, layers, csrf, uploads_enabled, navigation, metrics, total_owned)
}

fn render_index(
    page: &OwnedBooksPage,
    covers: &HashSet<u64>,
    layers: Option<&[OwnedLayerSummary]>,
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
                    r#"<path d="M12 5v15M3 4c4 0 7 1 9 3 2-2 5-3 9-3v14c-4 0-7 1-9 3-2-2-5-3-9-3z"/></svg>"#,
                    r#"<span aria-hidden="true">Обложка</span></div>"#,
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
            let info = metrics.facts.get(&book.id);
            let status = admin_status(book.id, &book.state);
            let workspace = format!("/books/{}", book.id);
            let date = card_metrics::relative_update(book.last_release_date.as_deref());
            let reading = metrics.reading.get(&book.id);
            let income = metrics.income.get(&book.id);
            let counts = card_metrics::chapter_counts(book.chapter_count, book.paid_count);
            let rating_and_thanks = card_metrics::reading_metrics(reading);
            let finance = card_metrics::bottom_metrics(reading, income);
            let selection = snapshot.map_or_else(String::new, |_| {
                format!(
                    r#"<input type="checkbox" class="owner-book-select" data-owner-select-id="{}" aria-label="Выбрать книгу: {}" hidden>"#,
                    book.id, escape_html(&book.title)
                )
            });
            let secondary = info
                .and_then(|v| v.alternative_title.as_deref().or(Some(v.original_title.as_str())))
                .filter(|value| !value.trim().is_empty() && *value != book.title)
                .map_or_else(String::new, |value| {
                    let value = escape_html(value);
                    format!(r#"<div class="owner-book-secondary-title" title="{value}">{value}</div>"#)
                });
            let taxonomy = info.map_or_else(String::new, |v| {
                let labels = v.genres.iter().chain(v.tags.iter()).map(|s| escape_html(s)).collect::<Vec<_>>().join(" · ");
                if labels.is_empty() { String::new() } else {
                    format!(r#"<div class="owner-book-taxonomy" title="{labels}">{labels}</div>"#)
                }
            });
            let category = info.and_then(|v| category_label(&v.catalog_section)).map_or_else(String::new, |s| {
                format!(r#"<span class="owner-book-chip">{s}</span>"#)
            });
            let project = info.map_or_else(String::new, |v| translation_status(&v.project_status));
            let registration = info.map_or_else(String::new, |v| format!(
                r#"<span title="Дата регистрации книги (МСК)">С {}</span>"#,
                escape_html(&v.registered_date)
            ));
            let queue = queue_badge(book.id, info);
            let add_actions = if matches!(book.state.as_str(), "deletion" | "blocked" | "unknown") {
                String::new()
            } else {
                format!(r#"<a class="text-link" href="/me/books/{id}/chapters/new">+ Глава</a>
<a class="text-link" href="/me/books/{id}/chapters/import">Импорт</a>"#, id=book.id)
            };
            write!(
                &mut list,
                r#"<li class="author-workspace__book"><div class="author-workspace__book-summary">{cover}<div class="owner-book-copy">
<div class="owner-book-heading"><div class="owner-book-titles"><h3><a class="author-book-link" href="{workspace}">{title}</a></h3>{secondary}</div>
<div class="owner-book-badges"><div class="owner-book-badge-line">{category}<span class="owner-book-chip">Создатель</span>{selection}</div>{status}</div></div>
{taxonomy}
<div class="owner-book-meta">{counts}{queue}{rating_and_thanks}</div>
<div class="owner-book-quick-actions author-workspace__actions">{project}{date}<span class="owner-book-action-spacer"></span>{add_actions}
<a class="owner-book-gear text-link" href="/me/books/{id}/settings" aria-label="Свойства книги" title="Свойства книги"><svg aria-hidden="true" focusable="false" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="3"/><path d="M12 2v3m0 14v3M2 12h3m14 0h3M5 5l2 2m10 10 2 2M5 19l2-2M17 7l2-2"/><circle cx="12" cy="12" r="7"/></svg></a></div>
<div class="owner-book-bottom">{registration}{finance}<a class="text-link owner-book-statistics" href="/books/{id}/stats/reading?days=7">Статистика</a></div>
</div></div></li>"#,
                id = book.id,
                title = escape_html(&book.title),
            )
            .expect("write String");
        }
        list.push_str("</ul>");
    }
    if let Some(nav) = snapshot.filter(|nav| nav.total > 0) {
        list = selection_list(&list, nav, csrf);
    }
    if snapshot.is_some() {
        list.push_str(r#"<script src="/assets/owner-book-selection.js" defer></script>"#);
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
        .replace("<!--BOOK_PAGINATION-->", &navigation)
        .replace("<!--LAYER_SECTION-->", &layer_section);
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

fn admin_status(id: i64, state: &str) -> String {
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
    if link {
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

fn queue_badge(id: i64, facts: Option<&OwnerBookCardFacts>) -> String {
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
    format!(r#"<a class="owner-book-queue {tone}" href="/me/books/{id}/settings/delayed-publication" title="{hint}" aria-label="Очередь: {text}. {hint}"><svg aria-hidden="true" focusable="false" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><circle cx="12" cy="12" r="9"/><path d="M12 7v5l3 2"/></svg>{text}</a>"#)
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
        ("all", "Все состояния"),
        ("published", "Опубликованные"),
        ("moderation", "На модерации"),
        ("unpublished", "Не опубликованы"),
        ("rejected", "Отказано"),
        ("hidden", "Скрытые"),
        ("blocked", "Заблокированные"),
        ("deletion", "Ожидают удаления"),
    ]
    .into_iter()
    .map(|(value, label)| option(value, label, spec.filter == value))
    .collect::<String>();
    let translation = [
        ("all", "Все статусы перевода"),
        ("ongoing", "В процессе"),
        ("completed", "Завершён"),
        ("paused", "Приостановлен"),
        ("abandoned", "Заброшен"),
    ].into_iter().map(|(value, label)| option(value, label, spec.translation == value)).collect::<String>();
    let category = [
        ("all", "Все категории"),
        ("novels/chinese", "Китайские"),
        ("novels/korean", "Корейские"),
        ("novels/japanese", "Японские"),
        ("novels/original", "Авторские"),
        ("fanfic/translated", "Фанфики"),
    ].into_iter().map(|(value, label)| option(value, label, spec.category == value)).collect::<String>();
    let schedule = [
        ("all", "Любое расписание"),
        ("enabled", "Расписание включено"),
        ("disabled", "Расписание выключено"),
    ].into_iter().map(|(value, label)| option(value, label, spec.schedule == value)).collect::<String>();
    let mut team = option("all", "Все команды", spec.team.is_none())
        + &option("none", "Без команды", spec.team == Some(0));
    if let Some(teams) = nav.teams {
        for (id, name) in teams {
            team.push_str(&option(&id.to_string(), &escape_html(name), spec.team == Some(*id)));
        }
    }
    // A previously selected team can disappear after a transfer. Preserve
    // the selection without disclosing any name outside the current scope.
    if let Some(id) = spec.team.filter(|id| *id > 0) {
        if !nav.teams.is_some_and(|teams| teams.iter().any(|(team, _)| *team == id)) {
            team.push_str(&option(&id.to_string(), "Ранее выбранная команда", true));
        }
    }
    let teams_note = if nav.teams.is_none() {
        r#"<span class="text-muted">Список команд временно недоступен</span>"#
    } else {
        ""
    };
    let reserve = [
        ("all", "Любой запас"),
        ("lt3", "Запас менее 3 дней"),
        ("lt7", "Запас менее 7 дней"),
    ].into_iter().map(|(value, label)| option(value, label, spec.reserve == value)).collect::<String>();
    let reset = if spec.is_filtered() {
        format!(r#"<a class="text-link" href="/me/books?sort={}&amp;direction={}&amp;page_size={}&amp;refresh=1">Сбросить фильтры</a>"#,
            spec.sort.as_str(), if spec.descending { "desc" } else { "asc" }, spec.page_size)
    } else {
        String::new()
    };
    let sorts = [
        (OwnedBookSort::Registered, "По регистрации"),
        (OwnedBookSort::Title, "По названию"),
        (OwnedBookSort::Chapters, "По числу глав"),
        (OwnedBookSort::Release, "По последнему выпуску"),
        (OwnedBookSort::DailyViews, "По просмотрам за день"),
        (OwnedBookSort::MonthIncome, "По доходу за месяц"),
        (OwnedBookSort::Reserve, "По запасу публикаций"),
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
        r#"<form class="owner-book-filters" method="get" action="/me/books" aria-label="Поиск и фильтры" data-owner-list data-snapshot="{token}" data-page="{page}">
<input type="hidden" name="refresh" value="1">
<input type="search" name="q" value="{}" maxlength="160" placeholder="Название или ID" aria-label="Название или ID">
<select name="status" aria-label="Административное состояние книги">{filters}</select>
<select name="translation" aria-label="Статус перевода">{translation}</select>
<select name="category" aria-label="Категория книги">{category}</select>
<select name="schedule" aria-label="Расписание книги">{schedule}</select>
<select name="team" aria-label="Команда книги">{team}</select>{teams_note}
<select name="reserve" aria-label="Запас публикаций">{reserve}</select>
<select name="sort" aria-label="Сортировка книг">{sorts}</select>
<select name="direction" aria-label="Направление сортировки">{directions}</select>
<select name="page_size" aria-label="Книг на странице">{sizes}</select>
<button class="ui-button ui-button--ghost" type="submit">Обновить список</button>{reset}</form>
<p class="owner-book-count">Найдено: {}</p>"#,
        escape_html(&spec.search),
        nav.total,
        token = escape_html(nav.token),
        page = nav.page,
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
</div>"#,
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

#[cfg(test)]
mod tests {
    use super::*;

    fn facts() -> OwnerBookCardFacts {
        OwnerBookCardFacts {
            id: 1,
            original_title: String::new(),
            alternative_title: None,
            project_status: "ongoing".into(),
            catalog_section: String::new(),
            genres: vec![],
            tags: vec![],
            registered_date: String::new(),
            enabled: true,
            waiting: 8,
            blocked: false,
            reserve_days: Some(7),
            next_moscow: Some("02.01.2027 06:00".into()),
            last_moscow: Some("09.01.2027 06:00".into()),
        }
    }

    #[test]
    fn queue_color_and_empty_completion_are_independent_of_translation_state() {
        let mut v = facts();
        for (days, tone) in [(7, "is-ok"), (6, "is-warn"), (3, "is-warn"), (2, "is-low"), (0, "is-low")] {
            v.reserve_days = Some(days);
            let html = queue_badge(1, Some(&v));
            assert!(html.contains(tone));
            assert!(html.contains(&format!("8 / {days} дн.")));
            assert!(html.contains("02.01.2027 06:00"));
        }
        v.enabled = false;
        let disabled = queue_badge(1, Some(&v));
        assert!(disabled.contains("is-neutral"));
        assert!(!disabled.contains("дн."));
        v.enabled = true;
        v.blocked = true;
        let blocked = queue_badge(1, Some(&v));
        assert!(blocked.contains("is-neutral"));
        assert!(!blocked.contains("дн."));
        v.blocked = false;
        v.waiting = 0;
        assert!(queue_badge(1, Some(&v)).contains("is-low"));
        v.project_status = "completed".into();
        assert!(queue_badge(1, Some(&v)).contains("is-neutral"));
        assert!(queue_badge(1, None).contains("Данные очереди недоступны"));
        assert!(translation_status("planned").is_empty());
    }
}
