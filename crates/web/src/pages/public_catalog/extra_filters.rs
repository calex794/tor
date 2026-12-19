//! Native SSR extra filters, usable under the existing private CSP.
use super::{escape_html, CatalogExtra};
use std::fmt::Write as _;

pub(super) fn render(extra: Option<&CatalogExtra>) -> String {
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
    out.push_str("</select></label>");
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
