use super::{catalog_taxonomy_selects, escape_html, CatalogAge, CatalogDisplay, CatalogPageQuery};
use std::fmt::Write as _;

pub(super) fn render(request: &CatalogPageQuery<'_>, display: CatalogDisplay<'_>) -> String {
    let view = display.view;
    let extra_count = [
        request.genre,
        request.tag,
        request.fandom,
        request.language,
        display.age.map(CatalogAge::as_str),
    ]
    .into_iter()
    .flatten()
    .filter(|value| !value.trim().is_empty())
    .count()
        + display.extra.map_or(0, |extra| extra.parameters().len());
    let sort_options = options(
        &[
            ("oldest", "Сначала добавленные"),
            ("newest", "Сначала новые"),
            ("title", "По названию"),
            ("author", "По автору"),
            ("relevance", "По релевантности"),
        ],
        request.sort,
        false,
    );
    let language_options = options(
        &[
            ("", "Все языки"),
            ("ru", "Русский"),
            ("en", "Английский"),
            ("zh", "Китайский"),
            ("ko", "Корейский"),
            ("ja", "Японский"),
            ("vi", "Вьетнамский"),
        ],
        request.language.unwrap_or(""),
        true,
    );
    let reset = if extra_count > 0 {
        // Reset facets, not the submitted query or explicitly selected layout.
        let mut params = Vec::new();
        if !request.query.trim().is_empty() {
            params.push(format!("q={}", super::encode_search_term(request.query)));
        }
        if request.sort != "oldest" {
            params.push(format!("sort={}", super::encode_search_term(request.sort)));
        }
        if let Some(value) = view {
            params.push(format!("view={}", super::encode_search_term(value)));
        }
        let href = if params.is_empty() {
            "/catalog".to_owned()
        } else {
            format!("/catalog?{}", params.join("&amp;"))
        };
        format!(r#"<a class="catalog-filters__reset" href="{href}">Сбросить</a>"#)
    } else {
        String::new()
    };
    let view_options = options(
        &[
            ("", "Как в настройках"),
            ("grid", "Плитка"),
            ("list", "Список"),
            ("covers", "Крупные"),
        ],
        view.unwrap_or(""),
        false,
    );
    let mut ages = vec![("", "Все доступные"), ("basic", "Без пометки")];
    for age in [CatalogAge::Adult, CatalogAge::ProAdult] {
        if display.age_access.allows(age) {
            ages.push((age.as_str(), age.label()));
        }
    }
    let age_options = options(&ages, display.age.map_or("", CatalogAge::as_str), false);
    let count = if extra_count == 0 {
        String::new()
    } else {
        format!(" <span class=\"catalog-filters__count\">{extra_count}</span>")
    };
    let form = include_str!("../../../templates/catalog_filters.html")
        .replace("<!--QUERY-->", &escape_html(request.query))
        .replace("<!--GENRE-->", &escape_html(request.genre.unwrap_or("")))
        .replace("<!--TAG-->", &escape_html(request.tag.unwrap_or("")))
        .replace("<!--FANDOM-->", &escape_html(request.fandom.unwrap_or("")))
        .replace("<!--SORT_OPTIONS-->", &sort_options)
        .replace("<!--LANGUAGE_OPTIONS-->", &language_options)
        .replace("<!--VIEW_OPTIONS-->", &view_options)
        .replace("<!--AGE_OPTIONS-->", &age_options)
        .replace(
            "<!--EXTRA_FIELDS-->",
            &super::extra_filters::render(display.extra, display.age_access.authenticated),
        )
        .replace("<!--ADVANCED_OPEN-->", " open")
        .replace("<!--FILTER_COUNT-->", &count)
        .replace("<!--RESET_LINK-->", &reset);
    catalog_taxonomy_selects::apply(
        form,
        request.options,
        request.genre,
        request.tag,
        request.fandom,
    )
}

fn options(values: &[(&str, &str)], current: &str, keep_unknown: bool) -> String {
    let mut out = String::new();
    for (value, label) in values {
        let selected = if *value == current { " selected" } else { "" };
        write!(
            out,
            "<option value=\"{}\"{selected}>{}</option>",
            escape_html(value),
            escape_html(label),
        )
        .expect("String");
    }
    if keep_unknown && !values.iter().any(|(value, _)| *value == current) {
        let safe = escape_html(current);
        write!(out, "<option value=\"{safe}\" selected>{safe}</option>").expect("String");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn query() -> CatalogPageQuery<'static> {
        CatalogPageQuery {
            query: "",
            language: None,
            genre: None,
            tag: None,
            fandom: None,
            cursor: None,
            previous_cursor: None,
            page_number: 1,
            sort: "oldest",
            total: Some(0),
            options: None,
        }
    }

    #[test]
    fn initial_catalog_keeps_search_available_and_sidebar_expanded() {
        let html = render(&query(), CatalogDisplay::default());
        assert!(html.contains("class=\"catalog-filters__advanced\" open>"));
        assert!(html.contains("form=\"catalog-filter-form\""));
        assert!(!html.contains("catalog-filters__reset"));
        assert!(html.contains("name=\"q\""));
        assert!(html.contains("<option value=\"ru\">Русский</option>"));
    }

    #[test]
    fn selected_filters_are_expanded_and_preserved_without_scripts() {
        let mut request = query();
        request.genre = Some("Фэнтези");
        request.language = Some("ru");
        request.sort = "newest";
        let html = render(&request, CatalogDisplay::default());
        assert!(html.contains("class=\"catalog-filters__advanced\" open>"));
        assert!(html.contains("class=\"catalog-filters__count\">2</span>"));
        assert!(html.contains("value=\"Фэнтези\" selected"));
        assert!(html.contains("value=\"ru\" selected>Русский"));
        assert!(html.contains("value=\"newest\" selected"));
    }

    #[test]
    fn reset_facets_keeps_search_sort_and_view() {
        let mut request = query();
        request.query = "marvel & dc";
        request.genre = Some("Fantasy");
        request.sort = "relevance";
        let html = render(
            &request,
            CatalogDisplay {
                view: Some("list"),
                ..CatalogDisplay::default()
            },
        );
        assert!(
            html.contains("href=\"/catalog?q=marvel%20%26%20dc&amp;sort=relevance&amp;view=list\"")
        );
        assert!(html.contains("value=\"relevance\" selected"));
    }

    #[test]
    fn unknown_language_and_query_are_preserved_as_escaped_text() {
        let mut request = query();
        request.language = Some("\"><script>bad</script>");
        request.query = "\" onfocus=\"bad";
        let html = render(&request, CatalogDisplay::default());
        assert!(!html.contains("<script>"));
        assert!(!html.contains(" onfocus=\""));
        assert!(html.contains("&lt;script&gt;bad&lt;/script&gt;"));
    }
}
