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
    let html = catalog_search_observed(&[row], query, &HashSet::new(), None, Some("list")).0;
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
fn complete_catalog_preserves_repeated_facets_and_hides_unauthorized_controls() {
    use tor_search::domain::catalog_filters::{CatalogCardDetails, CatalogExtras, CatalogViewer};
    let row = book(42, "Test");
    let query = CatalogPageQuery {
        query: "Test", language: None, genre: None, tag: None, fandom: None,
        cursor: Some("42"), previous_cursor: None, page_number: 1, sort: "newest",
        total: Some(21), options: None,
    };
    let extras = CatalogExtras {
        genres_all: vec!["fantasy".into(), "adventure".into()],
        ..CatalogExtras::default()
    };
    let details = std::collections::HashMap::from([(42, CatalogCardDetails {
        work_rating: Some("4.50".into()), chapter_count: 7,
        translator: Some("<test>".into()), ..CatalogCardDetails::default()
    })]);
    let ui = CatalogPresentation { extras: &extras, viewer: CatalogViewer::default(), details: &details, counts: None };
    let html = catalog_search_complete(&[row], query, &HashSet::new(), None, Some("grid"), Some(&ui)).0;
    assert!(html.contains("genres_all=fantasy&amp;genres_all=adventure"));
    assert!(html.contains("name=\"genres_all\" multiple"));
    assert!(!html.contains("name=\"age\""));
    assert!(!html.contains("name=\"library\""));
    assert!(html.contains("4,50"));
    assert!(html.contains("7 гл."));
    assert!(html.contains("&lt;test&gt;"));
    assert!(!html.contains("<test>"));
}

#[test]
fn complete_age_filter_uses_viewer_entitlements() {
    use tor_search::domain::catalog_filters::{CatalogExtras, CatalogViewer};
    let extras = CatalogExtras::default();
    let details = std::collections::HashMap::new();
    let query = CatalogPageQuery {
        query: "", language: None, genre: None, tag: None, fandom: None,
        cursor: None, previous_cursor: None, page_number: 1, sort: "oldest",
        total: Some(0), options: None,
    };
    for (adult, pro_adult) in [(false, false), (true, false), (true, true)] {
        let ui = CatalogPresentation {
            extras: &extras,
            viewer: CatalogViewer { authenticated: true, adult, pro_adult },
            details: &details,
            counts: None,
        };
        let html = complete::fields(&query, &ui);
        assert_eq!(html.contains("value=\"adult\""), adult);
        assert_eq!(html.contains("value=\"pro_adult\""), pro_adult);
        assert!(html.contains("name=\"library\""));
    }
}
