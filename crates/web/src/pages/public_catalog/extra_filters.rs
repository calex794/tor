//! Native SSR extra filters, usable under the existing private CSP.
use super::{escape_html, CatalogExtra};
use std::fmt::Write as _;

pub(super) fn render(extra: Option<&CatalogExtra>, authenticated: bool) -> String {
    let fallback = CatalogExtra::default();
    let extra = extra.unwrap_or(&fallback);
    let mut out = String::new();
    let origin = extra.original_language.as_deref().unwrap_or("");
    out.push_str(r#"<label for="catalog-origin">Язык оригинала<select class="ui-select" id="catalog-origin" name="original_language">"#);
    let languages = [
        ("", "Все языки"),
        ("zh", "Китайский"),
        ("en", "Английский"),
        ("ko", "Корейский"),
        ("ja", "Японский"),
        ("ru", "Русский"),
        ("vi", "Вьетнамский"),
    ];
    for (value, label) in languages {
        option(&mut out, value, label, origin);
    }
    if !languages.iter().any(|(value, _)| *value == origin) {
        option(&mut out, origin, origin, origin);
    }
    out.push_str(r#"</select></label><label for="catalog-status">Статус проекта<select class="ui-select" id="catalog-status" name="project_status">"#);
    for (value, label) in [
        ("", "Все статусы"),
        ("ongoing", "В процессе"),
        ("completed", "Завершён"),
        ("paused", "Приостановлен"),
        ("planned", "Запланирован"),
    ] {
        option(
            &mut out,
            value,
            label,
            extra.project_status.as_deref().unwrap_or(""),
        );
    }
    out.push_str(r#"</select></label><label for="catalog-price">Оплата<select class="ui-select" id="catalog-price" name="price">"#);
    for (value, label) in [
        ("", "Любая"),
        ("free_only", "Полностью бесплатно"),
        ("free", "Есть бесплатные главы"),
        ("paid", "Есть платные главы"),
    ] {
        option(&mut out, value, label, extra.price.as_deref().unwrap_or(""));
    }
    out.push_str("</select></label>");
    if authenticated {
        out.push_str(r#"<label for="catalog-library">Библиотека<select class="ui-select" id="catalog-library" name="library">"#);
        for (value, label) in [
            ("", "Все книги"),
            ("saved", "В библиотеке"),
            ("not_saved", "Не в библиотеке"),
            ("reading", "Читаю"),
            ("read", "Прочитано"),
            ("unread", "Не начато"),
        ] {
            option(
                &mut out,
                value,
                label,
                extra.library.as_deref().unwrap_or(""),
            );
        }
        out.push_str("</select></label>");
    }
    for (key, label, bound) in [
        ("price_min", "Цена главы от, PC", extra.price_min),
        ("price_max", "Цена главы до, PC", extra.price_max),
    ] {
        let value = bound.map(crate::pc_amount::amount).unwrap_or_default();
        write!(out, r#"<label for="catalog-{key}">{label}<input class="ui-input" inputmode="decimal" maxlength="20" id="catalog-{key}" name="{key}" value="{value}"></label>"#).expect("String");
    }
    for (key, label, bound) in [
        ("min_chapters", "Глав от", extra.min_chapters),
        ("max_chapters", "Глав до", extra.max_chapters),
    ] {
        let value = bound.map(|v| v.to_string()).unwrap_or_default();
        write!(out, r#"<label for="catalog-{key}">{label}<input class="ui-input" type="number" min="0" max="1000000" step="1" id="catalog-{key}" name="{key}" value="{value}"></label>"#).expect("String");
    }
    write!(
        out,
        r#"<label for="catalog-translator">Переводчик<input class="ui-input" id="catalog-translator" name="translator" value="{}" placeholder="Имя или @логин" maxlength="80"></label>"#,
        escape_html(extra.translator.as_deref().unwrap_or(""))
    )
    .expect("String");
    for (key, label, terms) in [
        (
            "include_genres",
            "Все выбранные жанры",
            &extra.include_genres,
        ),
        ("include_tags", "Все выбранные теги", &extra.include_tags),
        (
            "include_fandoms",
            "Все выбранные фэндомы",
            &extra.include_fandoms,
        ),
        ("exclude_genres", "Исключить жанры", &extra.exclude_genres),
        ("exclude_tags", "Исключить теги", &extra.exclude_tags),
        (
            "exclude_fandoms",
            "Исключить фэндомы",
            &extra.exclude_fandoms,
        ),
    ] {
        let value = escape_html(&terms.join(", "));
        write!(out, r#"<label for="catalog-{key}">{label}<input class="ui-input" id="catalog-{key}" name="{key}" value="{value}" placeholder="Через запятую" maxlength="492"></label>"#).expect("String");
    }
    out
}

fn option(out: &mut String, value: &str, label: &str, current: &str) {
    let selected = if value == current { " selected" } else { "" };
    write!(
        out,
        r#"<option value="{}"{selected}>{}</option>"#,
        escape_html(value),
        escape_html(label)
    )
    .expect("String");
}
