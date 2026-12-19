//! The original NEwBOO public catalogue layout, sourced from real TOR read data.
use super::{escape_html, layout, layout_with_support_widget};
use axum::response::Html;
use std::{collections::HashSet, fmt::Write};
use tor_search::services::catalog_taxonomy::CatalogTaxonomyView;

mod cards;
mod catalog_active_filters;
mod catalog_filters;
mod catalog_pagination;
mod catalog_taxonomy_selects;
mod day_top;
use cards::book_cards;
pub(crate) use day_top::{
    discovery_section as low_exposure_section, section as day_popularity_section,
};
use tor_contracts::exposure::{ExposureSurface, ObservationIssuer};
type Observer<'a> = Option<(&'a dyn ObservationIssuer, ExposureSurface)>;

#[derive(Clone, Debug)]
pub struct PublicBookCard {
    pub id: u64,
    pub title: String,
    pub language: String,
    pub author_name: Option<String>,
    pub genres: Vec<String>,
}

/// Group the already authorized latest-book rows without extra SQL queries.
/// These are shelves of recent books, never a popularity/rating recommendation.
fn recent_genre_shelves(
    books: &[PublicBookCard],
    covers: &HashSet<u64>,
    observer: Observer<'_>,
) -> String {
    let mut genres = Vec::<&str>::new();
    for book in books {
        for genre in &book.genres {
            let value = genre.trim();
            if !value.is_empty() && !genres.contains(&value) {
                genres.push(value);
                if genres.len() == 3 {
                    break;
                }
            }
        }
        if genres.len() == 3 {
            break;
        }
    }

    let mut html = String::new();
    let mut seen = HashSet::new();
    for (index, genre) in genres.into_iter().enumerate() {
        let matches: Vec<_> = books
            .iter()
            .filter(|book| book.genres.iter().any(|value| value.trim() == genre))
            .filter(|book| seen.insert(book.id))
            .take(4)
            .cloned()
            .collect();
        if matches.is_empty() {
            continue;
        }
        let genre_html = escape_html(genre);
        let genre_url = encode_search_term(genre);
        let label = format!("Недавно добавленные книги жанра {genre}");
        write!(
            html,
            r#"<section class="section home-genre-section" aria-labelledby="home-genre-{index}">
  <div class="container">
    <div class="home-section-header-row">
      <header class="ui-section-header">
        <h2 class="ui-section-header__title" id="home-genre-{index}">Новинки: {genre_html}</h2>
      </header>
      <a class="ui-button ui-button--ghost ui-button--small" href="/catalog?genre={genre_url}&amp;sort=newest">Все книги жанра</a>
    </div>
    {}
  </div>
</section>"#,
            book_cards(&matches, true, &label, covers, observer)
        )
        .expect("write genre shelf");
    }
    html
}

/// Public genre shortcuts use only the already-filtered homepage rows.
fn recent_genre_links(books: &[PublicBookCard]) -> String {
    let mut seen = Vec::<&str>::new();
    let mut links = String::new();
    for book in books {
        for genre in &book.genres {
            let genre = genre.trim();
            if genre.is_empty() || seen.contains(&genre) {
                continue;
            }
            seen.push(genre);
            write!(
                links,
                "<a class=\"home-genre-navigation__link\" href=\"/catalog?genre={}&amp;sort=newest\">{}</a>",
                encode_search_term(genre),
                escape_html(genre)
            )
            .expect("write genre shortcut");
            if seen.len() >= 5 {
                break;
            }
        }
        if seen.len() >= 5 {
            break;
        }
    }
    if links.is_empty() {
        return String::new();
    }
    format!(
        "<nav class=\"home-genre-navigation\" aria-label=\"Жанры новинок\"><span class=\"home-genre-navigation__label\">Жанры</span><div class=\"home-genre-navigation__links\">{links}</div></nav>"
    )
}

fn home_body(
    books: &[PublicBookCard],
    latest: bool,
    covers: &HashSet<u64>,
    updates: &[PublicBookCard],
    rising: &[PublicBookCard],
    genre_books: &[PublicBookCard],
    issuer: Option<&dyn ObservationIssuer>,
) -> Html<String> {
    let observer = issuer.map(|issuer| (issuer, ExposureSurface::Home));
    let content = include_str!("../../templates/home.html")
        .replace(
            "<!--HOME_GENRE_NAV-->",
            &if latest {
                recent_genre_links(books)
            } else {
                String::new()
            },
        )
        .replace(
            "<!--BOOKS_HEADING-->",
            if latest {
                "Недавно добавленные"
            } else {
                "Опубликованные книги"
            },
        )
        .replace(
            "<!--PUBLIC_BOOKS-->",
            &if latest && books.is_empty() {
                "<p class=\"ui-empty-state\">Других подходящих новинок пока нет.</p>".to_owned()
            } else {
                book_cards(books, latest, "Недавно добавленные книги", covers, observer)
            },
        )
        .replace(
            "<!--RECENT_RELEASES-->",
            &recent_release_section(updates, covers, observer),
        )
        .replace(
            "<!--RISING_READERS-->",
            &rising_section(rising, covers, observer),
        )
        .replace(
            "<!--GENRE_SHELVES-->",
            &if latest {
                recent_genre_shelves(genre_books, covers, observer)
            } else {
                String::new()
            },
        );
    // UI-05 belongs only on the homepage. Other public and account
    // pages keep their original trusted-script allowlist unchanged.
    let page = layout_with_support_widget(
        "Главная",
        "Пандаолейт — книги и переводы для чтения онлайн.",
        &content,
    );
    Html(page.0.replacen(
        "</head>",
        "  <script defer src=\"/assets/tor-home-order.js\"></script>\n</head>",
        1,
    ))
}

fn recent_release_section(
    books: &[PublicBookCard],
    covers: &HashSet<u64>,
    observer: Observer<'_>,
) -> String {
    if books.is_empty() {
        return String::new();
    }
    let mut html = String::from(
        r#"<section class="section home-release-section" aria-labelledby="home-releases"><div class="container"><div class="home-section-header-row"><header class="ui-section-header"><h2 id="home-releases" class="ui-section-header__title">Обновились</h2></header></div><div class="home-v10-update-list">"#,
    );
    for book in books {
        let Ok(id) = i64::try_from(book.id) else {
            continue;
        };
        let title = escape_html(&book.title);
        let cover = super::book_card_parts::mini_home_cover(book.id, covers.contains(&book.id));
        let observation = observer
            .map(|(issuer, surface)| {
                crate::flow_exposure::attributes(
                    Some(issuer),
                    tor_contracts::exposure::CardObservation {
                        book_id: id,
                        surface,
                        editorial: None,
                    },
                )
            })
            .unwrap_or_default();
        write!(
            html,
            r#"<article class="home-v10-update-row" data-home-update-id="{id}"{observation}><a class="home-update-book" data-flow-link href="/books/{id}" aria-label="{title}"><span class="home-update-cover">{cover}</span><strong class="home-update-title">{title}</strong></a><div class="home-update-copy"><!--HOME_RELEASE_DETAIL:{id}--></div></article>"#,
        )
        .expect("write release row");
    }
    html.push_str("</div></div></section>");
    html
}

fn rising_section(
    books: &[PublicBookCard],
    covers: &HashSet<u64>,
    observer: Observer<'_>,
) -> String {
    if books.is_empty() {
        return String::new();
    }
    format!(
        "<section class=\"section home-rising-section\" aria-labelledby=\"home-rising\"><div class=\"container\"><div class=\"home-section-header-row\"><header class=\"ui-section-header\"><h2 id=\"home-rising\" class=\"ui-section-header__title\">Набирают читателей</h2></header></div>{}</div></section>",
        book_cards(books, true, "Книги с ростом числа читателей", covers, observer)
    )
}

pub(crate) fn completed_section(
    books: &[PublicBookCard],
    covers: &HashSet<u64>,
    issuer: Option<&dyn ObservationIssuer>,
) -> String {
    if books.is_empty() {
        return String::new();
    }
    format!(
        r#"<section class="section home-completed-section"><div class="container"><div class="home-section-header-row"><header class="ui-section-header"><h2 class="ui-section-header__title">Завершённые произведения</h2></header></div>{}</div></section>"#,
        book_cards(
            books,
            true,
            "Завершённые произведения",
            covers,
            issuer.map(|issuer| (issuer, ExposureSurface::Home)),
        )
    )
}

pub fn home_observed(
    books: &[PublicBookCard],
    covers: &HashSet<u64>,
    updates: &[PublicBookCard],
    rising: &[PublicBookCard],
    genre_books: &[PublicBookCard],
    issuer: Option<&dyn ObservationIssuer>,
) -> Html<String> {
    home_body(books, true, covers, updates, rising, genre_books, issuer)
}

#[cfg(test)]
pub fn home_recent_with_growth(
    books: &[PublicBookCard],
    covers: &HashSet<u64>,
    updates: &[PublicBookCard],
    rising: &[PublicBookCard],
) -> Html<String> {
    home_body(books, true, covers, updates, rising, books, None)
}

/// Explicitly released books only; independent of the existing added-book shelf.
#[cfg(test)]
pub fn home_recent_with_updates(
    books: &[PublicBookCard],
    covers: &HashSet<u64>,
    updates: &[PublicBookCard],
) -> Html<String> {
    home_body(books, true, covers, updates, &[], books, None)
}

/// Demo mode cannot claim recent insertion order; only the PG projection can.
pub fn home(books: &[PublicBookCard]) -> Html<String> {
    home_body(books, false, &HashSet::new(), &[], &[], &[], None)
}

/// F-04 read model supplies descending creation identity, never a false daily top
/// or a claim about publication time, rating or personal recommendations.
#[cfg(test)]
pub fn home_recent_with_covers(books: &[PublicBookCard], covers: &HashSet<u64>) -> Html<String> {
    home_body(books, true, covers, &[], &[], books, None)
}

pub fn catalog(books: &[PublicBookCard]) -> Html<String> {
    let content = include_str!("../../templates/catalog.html")
        .replace(
            "<!--PUBLIC_BOOKS-->",
            &book_cards(books, false, "", &HashSet::new(), None),
        )
        .replace("<!--SEARCH_FORM-->", "")
        .replace("<!--ACTIVE_FILTERS-->", "");
    layout(
        "Каталог",
        "Опубликованные книги и переводы на Пандаолейт.",
        &content,
    )
}

fn encode_search_term(value: &str) -> String {
    let mut result = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
            result.push(char::from(byte));
        } else {
            write!(result, "%{byte:02X}").expect("string write");
        }
    }
    result
}

/// Presentation-only query state; rendering never makes independent PG reads.
pub struct CatalogPageQuery<'a> {
    pub query: &'a str,
    pub language: Option<&'a str>,
    pub genre: Option<&'a str>,
    pub tag: Option<&'a str>,
    pub fandom: Option<&'a str>,
    pub cursor: Option<&'a str>,
    pub previous_cursor: Option<&'a str>,
    pub page_number: u32,
    pub sort: &'a str,
    pub total: Option<u64>,
    pub options: Option<&'a CatalogTaxonomyView>,
}

#[cfg(test)]
pub fn catalog_search_with_covers(
    books: &[PublicBookCard],
    request: CatalogPageQuery<'_>,
    covers: &HashSet<u64>,
) -> Html<String> {
    catalog_search_observed(books, request, covers, None)
}
pub fn catalog_search_observed(
    books: &[PublicBookCard],
    request: CatalogPageQuery<'_>,
    covers: &HashSet<u64>,
    issuer: Option<&dyn ObservationIssuer>,
) -> Html<String> {
    let surface = if request.query.trim().is_empty() {
        ExposureSurface::Catalog
    } else {
        ExposureSurface::Search
    };
    let observer = issuer.map(|issuer| (issuer, surface));
    let active_filters = catalog_active_filters::render(&request);
    let pagination = catalog_pagination::render(&request);
    let controls = catalog_filters::render(&request);
    let CatalogPageQuery {
        query,
        language,
        genre,
        tag,
        fandom,
        total,
        ..
    } = request;
    let count_markup = total
        .map(|number| {
            format!("<p class=\"catalog-result-count\" role=\"status\">Найдено книг: {number}</p>")
        })
        .unwrap_or_default();
    let content = include_str!("../../templates/catalog.html")
        .replace(
            "<!--PUBLIC_BOOKS-->",
            &if books.is_empty()
                && (!query.trim().is_empty()
                    || language.is_some()
                    || genre.is_some()
                    || tag.is_some()
                    || fandom.is_some())
            {
                "<div class=\"ui-empty-state\"><h3>Книги не найдены</h3><p>Попробуйте изменить условия поиска.</p></div>".to_owned()
            } else {
                book_cards(books, false, "", covers, observer)
            },
        )
        .replace("<!--SEARCH_FORM-->", &controls)
        .replace("<!--ACTIVE_FILTERS-->", &format!("{active_filters}{count_markup}"))
        .replace("<!--PAGINATION-->", &pagination);
    layout(
        "Каталог",
        "Поиск опубликованных книг на Пандаолейт.",
        &content,
    )
}

#[cfg(test)]
pub fn home_recent(books: &[PublicBookCard]) -> Html<String> {
    home_body(books, true, &HashSet::new(), &[], &[], books, None)
}

#[cfg(test)]
pub fn catalog_search(books: &[PublicBookCard], request: CatalogPageQuery<'_>) -> Html<String> {
    catalog_search_with_covers(books, request, &HashSet::new())
}

#[cfg(test)]
mod home_tests {
    use super::*;

    fn book(id: u64, title: &str) -> PublicBookCard {
        PublicBookCard {
            id,
            title: title.to_owned(),
            language: "ru".to_owned(),
            author_name: None,
            genres: Vec::new(),
        }
    }

    #[test]
    fn recent_home_puts_real_books_directly_after_search_without_duplicate_carousel() {
        let html = home_recent(&[book(8, "Последняя книга"), book(3, "Ранняя")]).0;
        let search = html.find("id=\"home-search-query\"").expect("search");
        let first_book = html.find("href=\"/books/8\"").expect("book");
        assert!(search < first_book);
        assert_eq!(html.matches("href=\"/books/8\"").count(), 1);
        assert!(html.contains("Недавно добавленные"));
        assert!(html.contains("Ранняя"));
        assert!(!html.contains("home-spotlight-card"));
        assert!(!html.contains("home-showcase"));
        assert!(!html.contains("Топ дня"));
        assert!(!html.contains("Рекомендуем для вас"));
    }

    #[test]
    fn recent_home_escapes_untrusted_metadata_everywhere() {
        let html = home_recent(&[PublicBookCard {
            id: 17,
            title: "<script>x</script>".into(),
            language: "ru".into(),
            author_name: Some("\" onclick=\"evil".into()),
            genres: vec!["<img>".into()],
        }])
        .0;
        assert!(!html.contains("<script>"));
        assert!(!html.contains("onclick=\"evil"));
        assert!(!html.contains("<img>"));
        assert!(html.contains("&lt;script&gt;"));
        assert!(html.contains("&quot; onclick=&quot;evil"));
    }

    #[test]
    fn library_genre_shortcuts_are_bounded_and_escaped() {
        let mut row = book(5, "Новинка");
        row.genres = vec![
            "Фэнтези".into(),
            "<img onerror=x>".into(),
            "Научная фантастика".into(),
        ];
        let html = home_recent(&[row]).0;
        assert!(html.contains("home-genre-navigation__link"));
        assert!(html.contains("&lt;img onerror=x&gt;"));
        assert!(!html.contains("> <img onerror=x>"));
        assert!(html.contains("/catalog?genre="));
    }

    #[test]
    fn f_04_recent_genres_are_from_real_rows_without_untrusted_html_or_fake_popularity() {
        let mut latest = book(12, "Новейшая");
        latest.genres = vec!["Научная фантастика".into(), "Фэнтези".into()];
        let mut older = book(10, "Другая");
        older.genres = vec!["Фэнтези".into(), "<img onerror=x>".into()];
        let mut last = book(9, "Третья");
        last.genres = vec!["Детектив".into()];
        let html = home_recent(&[latest, older, last]).0;
        assert!(html.contains("Новинки: Научная фантастика"));
        assert!(html.contains("Новинки: Фэнтези"));
        assert!(
            !html.contains("Новинки: Детектив"),
            "show at most three genres"
        );
        assert!(html.contains("/catalog?genre=%D0%9D%D0%B0%D1%83%D1%87%D0%BD%D0%B0%D1%8F%20%D1%84%D0%B0%D0%BD%D1%82%D0%B0%D1%81%D1%82%D0%B8%D0%BA%D0%B0&amp;sort=newest"));
        assert!(html.contains("&lt;img onerror=x&gt;"));
        assert!(!html.contains("<img onerror=x>"));
        assert!(!html.contains("Популярные книги"));
        assert!(!html.contains("Рекомендуем для вас"));

        let demo = home(&[book(1, "Не новая")]).0;
        assert!(!demo.contains("home-genre-section"));
        assert!(!home_recent(&[]).0.contains("home-genre-section"));
    }

    #[test]
    fn f_04_genre_shelves_respect_four_card_limit_and_latest_order() {
        let books = (1..=7)
            .rev()
            .map(|id| {
                let mut book = book(id, &format!("Книга {id}"));
                book.genres = vec!["фэнтези".into()];
                book
            })
            .collect::<Vec<_>>();
        let shelves = recent_genre_shelves(&books, &HashSet::new(), None);
        assert_eq!(
            shelves
                .matches("class=\"book-mini-card book-mini-card--shelf\"")
                .count(),
            4
        );
        assert!(shelves.contains("href=\"/books/7\""));
        assert!(!shelves.contains("href=\"/books/3\""));
    }

    #[test]
    fn empty_recent_home_never_invents_featured_books() {
        let html = home_recent(&[]).0;
        assert!(!html.contains("home-spotlight-card"));
        assert!(html.contains("Других подходящих новинок пока нет."));
    }

    #[test]
    fn only_verified_public_cover_ids_render_same_origin_images() {
        let cards = [book(8, "Книга 8"), book(3, "Книга 3")];
        let available = HashSet::from([8_u64]);
        let home = home_recent_with_covers(&cards, &available).0;
        assert!(!home.contains(r#"src="/covers/8/main.webp""#));
        assert!(home.contains(r#"src="/covers/8/card.webp""#));
        assert!(!home.contains("/covers/3/"));
        assert!(home.contains("Нет обложки"));
        assert!(!home.contains("staging/covers"));
        let catalog = catalog_search_with_covers(
            &cards,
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
                total: Some(2),
                options: None,
            },
            &available,
        )
        .0;
        assert!(catalog.contains(r#"src="/covers/8/card.webp""#));
        assert!(!catalog.contains("/covers/3/"));
    }

    #[test]
    fn h_10_cards_match_original_public_neboo_author_only_metadata() {
        let mut card = book(42, "Пробная новелла");
        card.author_name = Some("Имя автора".into());
        card.genres = vec!["Детектив".into()];
        let html = catalog(&[card]).0;
        assert!(html.contains("book-mini-card__cover book-shimmer"));
        assert!(html.contains("<div class=\"book-mini-card__meta\">Имя автора</div>"));
        assert!(!html.contains("Язык: ru"));
        assert!(!html.contains("Жанры:"));
        assert!(!html.contains("Лайков:"));
    }

    #[test]
    fn h_11_card_author_is_html_escaped() {
        let mut card = book(43, "Название");
        card.author_name = Some("<img src=x onerror=evil()>".into());
        let html = catalog(&[card]).0;
        assert!(html.contains("&lt;img src=x onerror=evil()&gt;"));
        assert!(!html.contains("<img src=x"));
    }

    #[test]
    fn releases_render_once_and_escape_untrusted_text() {
        let mut release = book(91, "<script>bad</script>");
        release.author_name = Some("<img src=x>".into());
        let html = home_recent_with_updates(&[book(2, "Новая")], &HashSet::new(), &[release]).0;
        assert!(html.contains("Обновились"));
        assert!(html.contains("href=\"/books/91\""));
        assert!(html.contains("&lt;script&gt;bad&lt;/script&gt;"));
        // The home update row does not present the original author as translator.
        assert!(!html.contains("&lt;img src=x&gt;"));
        assert!(!html.contains("<script>bad</script>"));
        assert_eq!(html.matches("home-release-section").count(), 1);
        let empty = home_recent_with_updates(&[book(2, "Новая")], &HashSet::new(), &[]).0;
        assert!(!empty.contains("home-release-section"));
    }

    #[test]
    fn rising_section_only_renders_genuine_input_and_escapes_titles() {
        let page = home_recent_with_growth(
            &[book(2, "Новая")],
            &HashSet::new(),
            &[],
            &[book(17, "<script>bad</script>")],
        )
        .0;
        assert!(page.contains("Набирают читателей"));
        assert!(page.contains("href=\"/books/17\""));
        assert!(page.contains("&lt;script&gt;bad&lt;/script&gt;"));
        assert!(!page.contains("<script>bad</script>"));
        let empty = home_recent_with_growth(&[book(2, "Новая")], &HashSet::new(), &[], &[]).0;
        assert!(!empty.contains("home-rising-section"));
    }

    #[test]
    fn demo_home_must_not_claim_latest_order() {
        let html = home(&[book(1, "Demo")]).0;
        assert!(!html.contains("Недавно добавленные"));
        assert!(!html.contains("home-spotlight-card"));
        assert!(html.contains("Опубликованные книги"));
    }
}
