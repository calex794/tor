use super::*;

fn book(id: u64, title: &str) -> PublicBookCard {
    PublicBookCard {
        id,
        title: title.into(),
        language: "ru".into(),
        author_name: None,
        genres: Vec::new(),
    }
}

#[test]
fn catalog_v5_explicit_view_is_preserved_in_native_controls_and_cursor_links() {
    let mut row = book(42, "Test");
    row.genres = vec!["Fantasy".into()];
    let query = CatalogPageQuery {
        query: "Test",
        language: None,
        genre: Some("Fantasy"),
        tag: None,
        fandom: None,
        cursor: Some("42"),
        previous_cursor: None,
        page_number: 1,
        sort: "newest",
        total: Some(21),
        options: None,
    };
    let html = catalog_search_observed(
        &[row],
        query,
        &HashSet::new(),
        None,
        CatalogDisplay {
            view: Some("list"),
            ..CatalogDisplay::default()
        },
    )
    .0;
    assert!(html.contains("data-catalog-view=\"list\""));
    assert!(html.contains("value=\"list\" selected"));
    assert!(html.contains("view=list&amp;after=42"));
    assert!(html.contains("view=list"));
    assert!(html.contains("id=\"catalog-filter-form\""));
    assert!(!html.contains("<!--CATALOG_VIEW-->"));
}

#[test]
fn catalog_v5_cards_use_real_genres_without_original_author() {
    let mut card = book(42, "Пробная новелла");
    card.author_name = Some("Имя автора".into());
    card.genres = vec!["Детектив".into()];
    let html = catalog(&[card]).0;
    assert!(html.contains("book-mini-card__cover book-shimmer"));
    assert!(html.contains("<div class=\"book-mini-card__meta\">Детектив</div>"));
    assert!(!html.contains("Имя автора"));
    assert!(!html.contains("Язык: ru"));
    assert!(!html.contains("Жанры:"));
    assert!(!html.contains("Лайков:"));
}

#[test]
fn catalog_v5_card_genre_is_html_escaped() {
    let mut card = book(43, "Название");
    card.genres = vec!["<img src=x onerror=evil()>".into()];
    let html = catalog(&[card]).0;
    assert!(html.contains("&lt;img src=x onerror=evil()&gt;"));
    assert!(!html.contains("<img src=x"));
}

#[test]
fn catalog_v5_age_options_do_not_disclose_unavailable_levels() {
    let query = CatalogPageQuery {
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
    };
    let controls = catalog_filters::render(&query, CatalogDisplay::default());
    assert!(!controls.contains("name=\"library\""));
    assert!(controls.contains("value=\"basic\""));
    assert!(!controls.contains("value=\"adult\""));
    assert!(!controls.contains("value=\"pro_adult\""));
    let controls = catalog_filters::render(
        &query,
        CatalogDisplay {
            age: Some(CatalogAge::Adult),
            age_access: CatalogAgeAccess {
                authenticated: true,
                adult: true,
                pro_adult: false,
            },
            ..CatalogDisplay::default()
        },
    );
    assert!(controls.contains("name=\"library\""));
    assert!(controls.contains("value=\"adult\" selected"));
    assert!(!controls.contains("value=\"pro_adult\""));
}
