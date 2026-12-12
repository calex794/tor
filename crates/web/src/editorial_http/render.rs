use super::{display::render_cards, PATH};
use crate::pages::{admin_shell, escape_html, layout};
use axum::response::Html;
use std::fmt::Write;
use tor_accounts::services::security::generate_session_token;
use tor_ads::domain::editorial::{Campaign, CampaignPage, EditorialCard};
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
        r#"<p class="promotion-hint">Все даты и время вводятся в UTC (на 3 часа раньше Москвы). Расписание действует до указанного окончания; интервал — не более 366 суток.</p><div class="promotion-form-grid"><label>Начало (UTC)<input class="ui-input" type="datetime-local" name="starts_at_utc" step="1" value="{}" required></label><label>Окончание (UTC)<input class="ui-input" type="datetime-local" name="ends_at_utc" step="1" value="{}" required></label></div><label>Приоритет (0–100)<input class="ui-input" type="number" name="priority" min="0" max="100" value="{priority}" required></label><p class="promotion-hint">Более высокий приоритет получает преимущество перед другими допустимыми назначениями.</p>{target_input}"#,
        escape_html(start.strip_suffix('Z').unwrap_or("")),
        escape_html(end.strip_suffix('Z').unwrap_or(""))
    )
}

fn utc_label(value: &str) -> String {
    escape_html(&value.trim_end_matches('Z').replace('T', " "))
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
        r#"<article class="book-section-card promotion-record" data-editorial-management="{}" data-state="{}"><header class="promotion-record-header"><h2>{}</h2><span class="promotion-state">{status}</span></header><p>{} · Приоритет {}</p><dl class="promotion-meta"><dt>Начало (UTC)</dt><dd><time datetime="{}">{}</time></dd><dt>Окончание (UTC)</dt><dd><time datetime="{}">{}</time></dd></dl><p>{availability}</p><p><a href="/odmen/audience/exposure?source=editorial&amp;campaign={}&amp;days=7">Показы и переходы</a> · <a href="/odmen/audience/reading?days=7">Подтверждённое чтение книг</a></p><details class="promotion-details"><summary>Служебные сведения</summary><p>Назначение №{}; книга №{}; ревизия {}.</p></details>"#,
        c.id,
        escape_html(&c.status),
        escape_html(&c.title),
        slot_label(c.slot),
        c.priority,
        escape_html(&c.starts_at),
        utc_label(&c.starts_at),
        escape_html(&c.ends_at),
        utc_label(&c.ends_at),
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
pub(super) fn page(
    report: &CampaignPage,
    csrf: &str,
    enabled: bool,
    changed: Option<i64>,
) -> Html<String> {
    let mut content = String::from(
        r#"<section class="section"><div class="container promotion-workspace"><header class="ui-page-header"><div><h1 class="ui-page-header__title">Редакционное продвижение</h1><p>Продвигайте собственные книги на главной, в карточках книг и после бесплатных глав. Размещения не связаны с оплатой.</p></div></header><section class="book-section-card" data-testid="editorial-runtime-state"><h2>Состояние функции</h2>"#,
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
    content.push_str("<section class=\"book-section-card\"><h2>Новое назначение</h2><p>Создайте черновик, затем проверьте его и отдельно включите выдачу.</p>");
    write!(content,"<form class=\"admin-form promotion-form\" method=\"post\" action=\"{PATH}\" data-editorial-create>{}{}{}<label>ID книги<input class=\"ui-input\" type=\"text\" inputmode=\"numeric\" name=\"book_id\" pattern=\"[1-9][0-9]*\" required></label><p>ID находится в адресе карточки книги: /books/123. После сохранения доступен предпросмотр; новый черновик ещё не показывается.</p><label>Место<select class=\"ui-select\" name=\"slot\">",security(csrf),hidden("action","create"),hidden("expected_revision","0")).unwrap();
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
        "</select></label>{}<button class=\"ui-button ui-button--primary\" type=\"submit\">Создать черновик</button></form></section>",
        dates("", "", 0, None, true)
    )
    .unwrap();
    content.push_str(r#"<section class="promotion-records" aria-label="Назначения"><h2>Назначения</h2><p>Показы и переходы измеряются отдельно от чтения. Чтение за период не доказывает эффект конкретного размещения.</p>"#);
    if report.items.is_empty() {
        content.push_str(r#"<p data-testid="editorial-empty">Назначений пока нет.</p>"#);
    }
    for item in &report.items {
        content.push_str(&campaign(item, csrf));
    }
    if let Some(after) = report.next_cursor {
        write!(
            content,
            "<p><a href=\"{PATH}?after={after}\">Следующие назначения</a></p>"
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
