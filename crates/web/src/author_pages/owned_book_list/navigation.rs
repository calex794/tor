use super::*;

pub(super) fn owned_book_filters(page: &OwnedBooksPage) -> String {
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

pub(super) fn owned_book_pagination(page: &OwnedBooksPage) -> String {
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

pub(super) fn snapshot_filters(nav: &OwnedBookNavigation<'_>) -> String {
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
    ]
    .into_iter()
    .map(|(value, label)| option(value, label, spec.translation == value))
    .collect::<String>();
    let category = [
        ("all", "Все категории"),
        ("novels/chinese", "Китайские"),
        ("novels/korean", "Корейские"),
        ("novels/japanese", "Японские"),
        ("novels/original", "Авторские"),
        ("fanfic/translated", "Фанфики"),
    ]
    .into_iter()
    .map(|(value, label)| option(value, label, spec.category == value))
    .collect::<String>();
    let schedule = [
        ("all", "Любое расписание"),
        ("enabled", "Расписание включено"),
        ("disabled", "Расписание выключено"),
    ]
    .into_iter()
    .map(|(value, label)| option(value, label, spec.schedule == value))
    .collect::<String>();
    let mut team = option("all", "Все команды", spec.team.is_none())
        + &option("none", "Без команды", spec.team == Some(0));
    if let Some(teams) = nav.teams {
        for (id, name) in teams {
            team.push_str(&option(
                &id.to_string(),
                &escape_html(name),
                spec.team == Some(*id),
            ));
        }
    }
    // A previously selected team can disappear after a transfer. Preserve
    // the selection without disclosing any name outside the current scope.
    if let Some(id) = spec.team.filter(|id| *id > 0) {
        if !nav
            .teams
            .is_some_and(|teams| teams.iter().any(|(team, _)| *team == id))
        {
            team.push_str(&option(&id.to_string(), "Ранее выбранная команда", true));
        }
    }
    let teams_note = if nav.teams.is_none() {
        r#"<span class="text-muted">Список команд временно недоступен</span>"#
    } else {
        ""
    };
    let roles = [
        (WorkspaceRoleFilter::All, "Все роли"),
        (WorkspaceRoleFilter::Owner, "Создатель"),
        (WorkspaceRoleFilter::Translator, "Переводчик"),
        (WorkspaceRoleFilter::Moderator, "Модератор"),
    ]
    .into_iter()
    .map(|(role, label)| option(role.as_str(), label, spec.role == role))
    .collect::<String>();
    let reserve = [
        ("all", "Любой запас"),
        ("lt3", "Запас менее 3 дней"),
        ("lt7", "Запас менее 7 дней"),
    ]
    .into_iter()
    .map(|(value, label)| option(value, label, spec.reserve == value))
    .collect::<String>();
    let reset = if spec.is_filtered() {
        format!(
            r#"<a class="text-link" href="/me/books?sort={}&amp;direction={}&amp;page_size={}&amp;refresh=1">Сбросить фильтры</a>"#,
            spec.sort.as_str(),
            if spec.descending { "desc" } else { "asc" },
            spec.page_size
        )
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
<select name="role" aria-label="Роль пользователя">{roles}</select>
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

pub(super) fn snapshot_pagination(nav: &OwnedBookNavigation<'_>) -> String {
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
pub(super) fn selection_list(list: &str, nav: &OwnedBookNavigation<'_>, csrf: &str) -> String {
    format!(
        r#"<div data-owner-selection data-snapshot="{}" data-total="{}">
<div class="owner-selection-controls" data-owner-selection-controls hidden>
<label><input type="checkbox" data-owner-select-page> Выбрать страницу</label>
<button type="button" class="ui-button ui-button--ghost" data-owner-select-all>Выбрать все доступные для массовых операций</button>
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
        nav.bulk_ids.len(),
        escape_html(csrf),
        escape_html(nav.token),
        escape_html(csrf),
        escape_html(nav.token),
        escape_html(csrf),
        escape_html(nav.token),
    )
}

