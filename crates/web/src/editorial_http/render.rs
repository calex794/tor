use super::{display::render_cards, PATH};
use crate::pages::{admin_shell, escape_html, layout};
use axum::response::Html;
use std::fmt::Write;
use tor_accounts::services::security::generate_session_token;
use tor_ads::domain::editorial::{
    Campaign, CampaignBook, CampaignBookMatches, CampaignFilter, CampaignPage, EditorialCard,
};
use time::{OffsetDateTime, UtcOffset, format_description::well_known::Rfc3339, macros::format_description};
use tor_contracts::exposure::PromotionSlot;

fn slot_label(slot: PromotionSlot) -> &'static str {
    match slot {
        PromotionSlot::HomePromoStrip => "Промополоса главной",
        PromotionSlot::HomeFeatured => "Главная",
        PromotionSlot::BookDetailRelated => "Карточка книги",
        PromotionSlot::ChapterEndFree => "После бесплатной главы",
    }
}
fn hidden(name: &str, value: &str) -> String {
    format!(
        "<input type=\"hidden\" name=\"{name}\" value=\"{}\">",
        escape_html(value)
    )
}
fn security(csrf: &str) -> String {
    format!(
        "{}{}",
        hidden("csrf_token", csrf),
        hidden("command_key", &generate_session_token())
    )
}
fn msk_local(value: &str) -> Option<String> {
    let utc = OffsetDateTime::parse(value, &Rfc3339).ok()?;
    utc.to_offset(UtcOffset::from_hms(3, 0, 0).ok()?)
        .format(format_description!("[year]-[month]-[day]T[hour]:[minute]:[second]"))
        .ok()
}

fn msk_label(value: &str) -> String {
    msk_local(value).map_or_else(
        || "Время недоступно".to_owned(),
        |local| local.replace('T', " "),
    )
}

fn dates(start: &str, end: &str, priority: i16, target: Option<i64>, show_target: bool) -> String {
    let target_input = if show_target {
        format!(
            r#"<label>Цель наблюдений за 24 часа<input class="ui-input" type="text" inputmode="numeric" pattern="[1-9][0-9]*" name="daily_view_target" value="{}"></label><p class="promotion-hint">Только верхняя витрина. Пустое поле оставляет обычный вес. Цель не является гарантией показов или платным лимитом; корректировка возможна после полного подтверждённого окна.</p>"#,
            target.map(|value| value.to_string()).unwrap_or_default()
        )
    } else {
        String::new()
    };
    format!(
        r#"<p class="promotion-hint">Время вводится по Москве (UTC+3), независимо от часового пояса браузера. Интервал — не более 366 суток.</p><div class="promotion-form-grid"><label>Начало (МСК)<input class="ui-input" type="datetime-local" name="starts_at_msk" step="1" value="{}" required></label><label>Окончание (МСК)<input class="ui-input" type="datetime-local" name="ends_at_msk" step="1" value="{}" required></label></div><label>Приоритет (0–100)<input class="ui-input" type="number" name="priority" min="0" max="100" value="{priority}" required></label><p class="promotion-hint">Более высокий приоритет получает преимущество перед другими допустимыми назначениями.</p>{target_input}"#,
        escape_html(&msk_local(start).unwrap_or_default()),
        escape_html(&msk_local(end).unwrap_or_default())
    )
}

fn campaign(c: &Campaign, csrf: &str) -> String {
    let status = match c.status.as_str() {
        "draft" => "Черновик",
        "active" => "Включено в заданном интервале",
        "paused" => "Приостановлено",
        "ended" => "Завершено",
        _ => "Неизвестно",
    };
    let availability = if c.discoverable {
        "Доступность и возраст проверяются для каждого зрителя."
    } else {
        "Книга сейчас недоступна для продвижения; выдача остановлена."
    };
    let mut body = format!(
        r#"<article class="book-section-card promotion-record" data-editorial-management="{}" data-state="{}"><header class="promotion-record-header"><h2>{}</h2><span class="promotion-state">{status}</span></header><p>{} · Приоритет {}</p><dl class="promotion-meta"><dt>Начало (МСК)</dt><dd><time datetime="{}">{}</time></dd><dt>Окончание (МСК)</dt><dd><time datetime="{}">{}</time></dd></dl><p>{availability}</p><p><a href="/odmen/audience/exposure?source=editorial&amp;campaign={}&amp;days=7">Показы и переходы</a> · <a href="/odmen/audience/reading?days=7">Подтверждённое чтение книг</a></p><details class="promotion-details"><summary>Служебные сведения</summary><p>Назначение №{}; книга №{}; ревизия {}.</p></details>"#,
        c.id,
        escape_html(&c.status),
        escape_html(&c.title),
        slot_label(c.slot),
        c.priority,
        escape_html(&c.starts_at),
        escape_html(&msk_label(&c.starts_at)),
        escape_html(&c.ends_at),
        escape_html(&msk_label(&c.ends_at)),
        c.id,
        c.id,
        c.book_id,
        c.revision
    );
    if c.slot == PromotionSlot::HomePromoStrip {
        let target = c
            .daily_view_target
            .map(|value| value.to_string())
            .unwrap_or_else(|| "Не задана".into());
        write!(
            body,
            "<p data-home-daily-target>Цель наблюдений за 24 часа: {target}</p>"
        )
        .unwrap();
    }
    if c.status != "ended" {
        let options = if c.status == "active" {
            "<option value=\"pause\">Приостановить</option>"
        } else {
            "<option value=\"activate\">Включить</option>"
        };
        write!(body,"<form class=\"admin-form promotion-form\" method=\"post\" action=\"{PATH}\" data-editorial-state=\"{}\">{}{}{}<label>Действие<select class=\"ui-select\" name=\"action\">{options}<option value=\"end\">Завершить навсегда</option></select></label><p class=\"promotion-hint\">Завершение необратимо. Для другого места или книги создайте новый черновик.</p><button class=\"ui-button ui-button--primary\" type=\"submit\">Применить</button></form>",c.id,security(csrf),hidden("campaign_id",&c.id.to_string()),hidden("expected_revision",&c.revision.to_string())).unwrap();
        if c.status != "active" {
            write!(body,"<details class=\"promotion-details\"><summary>Изменить расписание и приоритет</summary><form class=\"admin-form promotion-form\" method=\"post\" action=\"{PATH}\">{}{}{}{}{}{}{}<button class=\"ui-button ui-button--primary\" type=\"submit\">Сохранить изменения</button></form></details>",security(csrf),hidden("action","update"),hidden("campaign_id",&c.id.to_string()),hidden("expected_revision",&c.revision.to_string()),hidden("book_id",&c.book_id.to_string()),hidden("slot",c.slot.as_str()),dates(&c.starts_at,&c.ends_at,c.priority,c.daily_view_target,c.slot==PromotionSlot::HomePromoStrip)).unwrap();
        }
    }
    if c.discoverable {
        let preview = render_cards(
            &[EditorialCard {
                campaign_id: c.id,
                revision: c.revision,
                book_id: c.book_id,
                title: c.title.clone(),
                slot: c.slot,
            }],
            None,
        );
        write!(body,"<details class=\"promotion-details\" data-editorial-preview><summary>Предпросмотр карточки</summary><p>Предпросмотр не входит в статистику.</p>{preview}</details>").unwrap();
    }
    body.push_str("</article>");
    body
}
const STATES: [(&str, &str); 5] = [
    ("all", "Все статусы"),
    ("draft", "Черновики"),
    ("active", "Включённые"),
    ("paused", "Приостановленные"),
    ("ended", "Завершённые"),
];

fn filters(filter: CampaignFilter<'_>) -> String {
    let mut html = format!(
        r#"<form method="get" action="{PATH}" class="admin-form promotion-form"><label>Статус кампании<select class="ui-select" name="status">"#
    );
    for (value, label) in STATES {
        let selected = if filter.status.unwrap_or("all") == value { " selected" } else { "" };
        write!(html, r#"<option value="{value}"{selected}>{label}</option>"#).expect("status");
    }
    write!(
        html,
        r#"</select></label><label>Точный ID книги<input class="ui-input" name="book_id" inputmode="numeric" pattern="[1-9][0-9]*" maxlength="19" value="{}"></label><button class="ui-button" type="submit">Применить</button><a href="{PATH}">Сбросить</a></form>"#,
        filter.book_id.map_or_else(String::new, |id| id.to_string()),
    ).expect("book filter");
    html
}

fn next_path(filter: CampaignFilter<'_>, after: i64) -> String {
    let mut path = format!("{PATH}?after={after}&status={}", filter.status.unwrap_or("all"));
    if let Some(book) = filter.book_id {
        write!(path, "&book_id={book}").expect("book filter");
    }
    path
}

pub(super) struct BookPicker<'a> {
    pub term: Option<&'a str>,
    pub selected: Option<&'a CampaignBook>,
    pub matches: &'a CampaignBookMatches,
}

fn select_book_path(filter: CampaignFilter<'_>, id: i64) -> String {
    let mut path = format!("{PATH}?create_book={id}&status={}", filter.status.unwrap_or("all"));
    if let Some(book) = filter.book_id {
        write!(path, "&book_id={book}").expect("book filter");
    }
    if let Some(after) = filter.after {
        write!(path, "&after={after}").expect("campaign cursor");
    }
    path
}

fn book_picker(filter: CampaignFilter<'_>, picker: &BookPicker<'_>) -> String {
    let mut out = format!(
        r#"<form method="get" action="{PATH}" class="admin-form promotion-form" data-editorial-book-search>{}<label>Название или ID книги<input class="ui-input" type="search" name="book_search" maxlength="100" value="{}" required></label>"#,
        hidden("status", filter.status.unwrap_or("all")),
        escape_html(picker.term.unwrap_or("")),
    );
    if let Some(id) = filter.book_id {
        out.push_str(&hidden("book_id", &id.to_string()));
    }
    if let Some(after) = filter.after {
        out.push_str(&hidden("after", &after.to_string()));
    }
    out.push_str(r#"<button class="ui-button" type="submit">Найти книгу</button></form>"#);
    if let Some(book) = picker.selected {
        write!(
            out,
            r#"<p data-editorial-book-selected="{}">Выбрана книга: <strong>{}</strong> (#{})</p>"#,
            book.id, escape_html(&book.title), book.id,
        ).expect("selected book");
    } else if picker.term.is_some() {
        if picker.matches.items.is_empty() {
            out.push_str(r#"<p data-testid="editorial-book-empty">Подходящих книг не найдено.</p>"#);
        } else {
            out.push_str(r#"<ul aria-label="Результаты поиска книг">"#);
            for book in &picker.matches.items {
                write!(
                    out,
                    r#"<li><a data-editorial-book-choice="{}" href="{}">{} (#{})</a></li>"#,
                    book.id,
                    escape_html(&select_book_path(filter, book.id)),
                    escape_html(&book.title),
                    book.id,
                ).expect("book choice");
            }
            out.push_str("</ul>");
            if picker.matches.has_more {
                out.push_str("<p>Показаны первые 20 книг. Уточните название или ID.</p>");
            }
        }
    }
    out
}

pub(super) fn page(
    report: &CampaignPage,
    csrf: &str,
    enabled: bool,
    changed: Option<i64>,
    filter: CampaignFilter<'_>,
    picker: BookPicker<'_>,
) -> Html<String> {
    let mut content = String::from(
        r#"<section class="section"><div class="container promotion-workspace"><header class="ui-page-header promotion-workspace__header"><h1 class="ui-page-header__title">Редакционное продвижение</h1></header><section class="book-section-card" data-testid="editorial-runtime-state"><h2>Состояние функции</h2>"#,
    );
    if !enabled {
        content.push_str("<p role=\"status\">Публичные размещения сейчас отключены. Назначения можно подготовить и проверить.</p>");
    } else {
        content.push_str("<p role=\"status\">Публичные размещения разрешены. Показ зависит от расписания, состояния назначения и доступности книги.</p>");
    }
    content.push_str("</section>");
    if let Some(id) = changed {
        write!(
            content,
            "<p role=\"status\">Изменения назначения №{id} сохранены.</p>"
        )
        .unwrap();
    }
    let open = if picker.term.is_some() || picker.selected.is_some() { " open" } else { "" };
    write!(
        content,
        r#"<section class="book-section-card"><details data-editorial-create-panel{open}><summary>Создать кампанию</summary><p>Создайте черновик, затем проверьте его и отдельно включите выдачу.</p>{}"#,
        book_picker(filter, &picker),
    ).expect("campaign book picker");
    write!(content,"<form class=\"admin-form promotion-form\" method=\"post\" action=\"{PATH}\" data-editorial-create>{}{}{}<label>ID книги<input class=\"ui-input\" type=\"text\" inputmode=\"numeric\" name=\"book_id\" pattern=\"[1-9][0-9]*\" maxlength=\"19\" value=\"{}\" required></label><p>Выберите найденную книгу или введите известный ID. После сохранения доступен предпросмотр; новый черновик ещё не показывается.</p><label>Место<select class=\"ui-select\" name=\"slot\">",security(csrf),hidden("action","create"),hidden("expected_revision","0"),picker.selected.map_or_else(String::new, |book| book.id.to_string())).unwrap();
    for slot in PromotionSlot::ALL {
        write!(
            content,
            "<option value=\"{}\">{}</option>",
            slot.as_str(),
            slot_label(slot)
        )
        .unwrap();
    }
    write!(
        content,
        "</select></label>{}<button class=\"ui-button ui-button--primary\" type=\"submit\">Создать черновик</button></form></details></section>",
        dates("", "", 0, None, true)
    )
    .unwrap();
    content.push_str(r#"<section class="promotion-records" aria-label="Назначения"><h2>Назначения</h2><p>Показы и переходы измеряются отдельно от чтения. Чтение за период не доказывает эффект конкретного размещения.</p>"#);
    content.push_str(&filters(filter));
    if report.items.is_empty() {
        content.push_str(r#"<p data-testid="editorial-empty">Назначений по выбранным условиям нет.</p>"#);
    }
    for item in &report.items {
        content.push_str(&campaign(item, csrf));
    }
    if let Some(after) = report.next_cursor {
        write!(
            content,
            "<p><a href=\"{}\">Следующие назначения</a></p>",
            escape_html(&next_path(filter, after))
        )
        .unwrap();
    }
    content.push_str("</section></div></section>");
    layout(
        "Редакционное продвижение",
        "Управление редакционными размещениями книг.",
        &admin_shell::render(PATH, &content),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picker_escapes_titles_and_keeps_registry_context() {
        let matches = CampaignBookMatches {
            items: vec![CampaignBook { id: 8, title: "<script>book</script>".into() }],
            has_more: true,
        };
        let filter = CampaignFilter {
            after: Some(12), status: Some("paused"), book_id: Some(4),
        };
        let markup = book_picker(filter, &BookPicker {
            term: Some("<test>"), selected: None, matches: &matches,
        });
        assert!(markup.contains("&lt;script&gt;book&lt;/script&gt;"));
        assert!(!markup.contains("<script>"));
        assert!(markup.contains("&lt;test&gt;"));
        assert!(markup.contains("create_book=8&amp;status=paused&amp;book_id=4&amp;after=12"));
        assert!(markup.contains("Показаны первые 20 книг"));
    }

    #[test]
    fn campaign_schedule_round_trips_moscow_midnight_and_preserves_filters() {
        assert_eq!(
            msk_local("2027-01-01T21:00:01Z").as_deref(),
            Some("2027-01-02T00:00:01")
        );
        assert!(msk_local("<script>").is_none());
        let filter = CampaignFilter {
            after: Some(12),
            status: Some("paused"),
            book_id: Some(4),
        };
        assert_eq!(
            next_path(filter, 9),
            "/odmen/promotion/editorial?after=9&status=paused&book_id=4"
        );
        assert!(filters(filter).contains(r#"value="paused" selected"#));
    }
}
