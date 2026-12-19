//! Real V5 metadata and controls. The renderer never reads PostgreSQL.
use super::{escape_html, CatalogPageQuery};
use std::{collections::HashMap, fmt::Write};
use tor_search::domain::catalog_filters::{
    CatalogCardDetails, CatalogExtras, CatalogFacetCounts, CatalogViewer,
};

pub struct CatalogPresentation<'a> {
    pub extras: &'a CatalogExtras,
    pub viewer: CatalogViewer,
    pub details: &'a HashMap<u64, CatalogCardDetails>,
    pub counts: Option<&'a CatalogFacetCounts>,
}

pub(super) fn label(key: &str) -> &'static str {
    match key {
        "genres_all" => "Жанр +",
        "genres_exclude" => "Без жанра",
        "tags_all" => "Тег +",
        "tags_exclude" => "Без тега",
        "fandoms_all" => "Фэндом +",
        "fandoms_exclude" => "Без фэндома",
        "original_language" => "Язык оригинала",
        "translator" => "Переводчик",
        "age" => "Возраст",
        "payment" => "Оплата",
        "library" => "Библиотека",
        "chapters_min" => "Глав от",
        "chapters_max" => "Глав до",
        "price_min" => "Цена главы от, PC",
        "price_max" => "Цена главы до, PC",
        "status" => "Статус",
        _ => "Фильтр",
    }
}

pub(super) fn value_label<'a>(key: &str, value: &'a str) -> &'a str {
    match (key, value) {
        ("age", "basic") => "Без пометки",
        ("age", "adult") => "18+",
        ("age", "pro_adult") => "21+",
        ("payment", "free") => "Без платных глав",
        ("payment", "paid") => "Есть платные главы",
        ("library", "saved") => "В библиотеке",
        ("library", "not_saved") => "Не в библиотеке",
        ("library", "reading") => "Читаю",
        ("library", "read") => "Прочитано",
        ("library", "unread") => "Не начато",
        _ => value,
    }
}

fn select(html: &mut String, key: &str, values: &[(&str, &str)], current: Option<&str>) {
    write!(html, r#"<label>{}<select class="ui-select" name="{key}"><option value="">Все</option>"#, label(key)).unwrap();
    for (value, title) in values {
        let selected = if current == Some(*value) { " selected" } else { "" };
        write!(html, r#"<option value="{}"{selected}>{}</option>"#, escape_html(value), escape_html(title)).unwrap();
    }
    if let Some(value) = current.filter(|v| !values.iter().any(|(key, _)| key == v)) {
        let safe = escape_html(value);
        write!(html, r#"<option value="{safe}" selected>{safe}</option>"#).unwrap();
    }
    html.push_str("</select></label>");
}

fn multi(
    html: &mut String,
    key: &str,
    kind: &str,
    selected: &[String],
    available: &[String],
    counts: Option<&CatalogFacetCounts>,
) {
    let mut values = available.to_vec();
    if let Some(counts) = counts {
        let prefix = format!("{kind}:");
        values.extend(counts.keys().filter_map(|k| k.strip_prefix(&prefix).map(str::to_owned)));
    }
    values.extend(selected.iter().cloned());
    values.sort();
    values.dedup();
    values.truncate(100);
    for value in selected {
        if !values.contains(value) {
            values.push(value.clone());
        }
    }
    write!(html, r#"<label>{}<select class="ui-select catalog-v5__multi" name="{key}" multiple size="4">"#, label(key)).unwrap();
    for value in &values {
        let safe = escape_html(value);
        let chosen = if selected.contains(value) { " selected" } else { "" };
        let suffix = counts.and_then(|m| m.get(&format!("{kind}:{value}")))
            .map(|n| format!(" ({n})")).unwrap_or_default();
        write!(html, r#"<option value="{safe}"{chosen}>{safe}{suffix}</option>"#).unwrap();
    }
    html.push_str("</select></label>");
}

fn input(html: &mut String, key: &str, value: &str) {
    let safe = escape_html(value);
    write!(html, r#"<label>{}<input class="ui-input" name="{key}" type="text" value="{safe}" maxlength="80"></label>"#, label(key)).unwrap();
}

pub(super) fn fields(request: &CatalogPageQuery<'_>, ui: &CatalogPresentation<'_>) -> String {
    let e = ui.extras;
    let mut html = format!(
        r#"<details class="catalog-v5__extra"{}><summary>Расширенные фильтры</summary><div class="catalog-v5__extra-fields">"#,
        if e.is_empty() { "" } else { " open" }
    );
    let empty = Vec::new();
    let genres = request.options.map(|o| &o.genres).unwrap_or(&empty);
    let tags = request.options.map(|o| &o.tags).unwrap_or(&empty);
    let fandoms = request.options.map(|o| &o.fandoms).unwrap_or(&empty);
    for (key, kind, current, available) in [
        ("genres_all", "genre", &e.genres_all, genres),
        ("genres_exclude", "genre", &e.genres_exclude, genres),
        ("tags_all", "tag", &e.tags_all, tags),
        ("tags_exclude", "tag", &e.tags_exclude, tags),
        ("fandoms_all", "fandom", &e.fandoms_all, fandoms),
        ("fandoms_exclude", "fandom", &e.fandoms_exclude, fandoms),
    ] {
        multi(&mut html, key, kind, current, available, ui.counts);
    }
    if ui.viewer.adult || ui.viewer.pro_adult {
        let mut ages = vec![("basic", "Без пометки")];
        if ui.viewer.adult { ages.push(("adult", "18+")); }
        if ui.viewer.pro_adult { ages.push(("pro_adult", "21+")); }
        select(&mut html, "age", &ages, e.age.as_deref());
    }
    select(&mut html, "original_language", &[
        ("ru", "Русский"), ("en", "Английский"), ("zh", "Китайский"),
        ("ko", "Корейский"), ("ja", "Японский"), ("vi", "Вьетнамский"),
    ], e.original_language.as_deref());
    select(&mut html, "payment", &[
        ("free", "Без платных глав"), ("paid", "Есть платные главы"),
    ], e.payment.as_deref());
    if ui.viewer.authenticated {
        select(&mut html, "library", &[
            ("saved", "В библиотеке"), ("not_saved", "Не в библиотеке"),
            ("reading", "Читаю"), ("read", "Прочитано"), ("unread", "Не начато"),
        ], e.library.as_deref());
    }
    input(&mut html, "translator", e.translator.as_deref().unwrap_or(""));
    input(&mut html, "status", e.status.as_deref().unwrap_or(""));
    let pairs = e.pairs();
    for key in ["chapters_min", "chapters_max", "price_min", "price_max"] {
        let value = pairs.iter().find(|(k, _)| *k == key).map(|(_, v)| v.as_str()).unwrap_or("");
        input(&mut html, key, value);
    }
    html.push_str("</div></details>");
    html
}

pub(super) fn card_details(d: &CatalogCardDetails) -> (String, String) {
    let age = match d.access_level.as_str() {
        "adult" => r#"<span class="catalog-card__age">18+</span>"#,
        "pro_adult" => r#"<span class="catalog-card__age">21+</span>"#,
        _ => "",
    };
    let mut html = String::from(r#"<div class="catalog-card__metrics">"#);
    if let Some(rating) = d.work_rating.as_deref() {
        write!(html, r#"<span title="Оценка произведения">★ {}</span>"#, escape_html(&rating.replace('.', ","))).unwrap();
    }
    write!(html, "<span>{} гл.</span></div>", d.chapter_count).unwrap();
    if let Some(translator) = d.translator.as_deref().filter(|s| !s.trim().is_empty()) {
        write!(html, r#"<div class="catalog-card__translator" title="Переводчик: {}">{}</div>"#, escape_html(translator), escape_html(translator)).unwrap();
    }
    if d.paid {
        html.push_str(r#"<div class="catalog-card__list-extra">Есть платные главы</div>"#);
    }
    let mut states = Vec::new();
    if d.saved { states.push("В библиотеке".to_owned()); }
    if d.chapter_count > 0 && d.read_count >= d.chapter_count {
        states.push("Прочитано".to_owned());
    } else if d.reading || d.read_count > 0 {
        states.push("Читаю".to_owned());
    }
    if d.new_chapters > 0 { states.push(format!("+{} новых", d.new_chapters)); }
    if !states.is_empty() {
        write!(html, r#"<div class="catalog-card__state">{}</div>"#, escape_html(&states.join(" · "))).unwrap();
    }
    for value in [&d.original_title, &d.original_language, &d.project_status] {
        if let Some(value) = value.as_deref().filter(|s| !s.trim().is_empty()) {
            write!(html, r#"<div class="catalog-card__list-extra">{}</div>"#, escape_html(value)).unwrap();
        }
    }
    if let Some(description) = d.description.as_deref().filter(|s| !s.trim().is_empty()) {
        write!(html, r#"<p class="catalog-card__description catalog-card__list-extra">{}</p>"#, escape_html(description)).unwrap();
    }
    (age.to_owned(), html)
}
