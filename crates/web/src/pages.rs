//! Server-rendered demo pages based on BookaRust source d11b27b43125b93e59809147e8e687203fa0753b.
use axum::{
    http::header,
    response::{Html, IntoResponse},
};
use std::fmt::Write;
mod account;
pub(crate) mod admin_shell;
pub(crate) mod book_detail_presentation;
mod layer_storefront;
pub use layer_storefront::{
    offer_page as layer_offer_page, purchase_error as layer_purchase_error,
    purchased_page as purchased_layers_page,
};
mod creators;
pub use creators::creator_follows;
mod referrals;
mod session_security;
#[allow(unused_imports)] // Old public renderer remains available for existing callers.
pub use account::{
    account_error_page, account_navigation, account_resume_cards, account_workspace, login_form,
    login_form_with_next, my_account, my_account_with_achievements,
    my_account_with_achievements_and_swap, my_account_with_achievements_refunds_and_swap,
    my_account_with_follow_updates, password_change_form, private_account_layout,
    registration_form, registration_form_with_error, registration_form_with_error_and_next,
    registration_form_with_next,
};
pub use referrals::referrals_page;
pub use session_security::active_sessions;
mod reader_free;
mod reader_free_comments;
mod reader_free_issues;
mod reader_guest;
pub(crate) mod reader_shell;
pub use reader_free::{reader_with_login_link, reader_with_public_discussions};
pub(crate) use reader_free::{reader_with_public_transport, FreeReaderTransport};
pub(crate) use reader_guest::guest_chapter;
mod reader_private;
#[allow(unused_imports)]
pub use reader_private::private_reader;
pub(crate) use reader_private::private_reader_with_transport;
pub use reader_private::{private_reader_with_options, PrivateReaderOptions};
mod paywall;
pub use paywall::{paid_chapter_paywall, paid_chapter_paywall_checkout};
mod checkout_page;
pub use checkout_page::{chapter_purchase_form, chapter_purchase_problem, package_only_notice};
mod reader_paid;
pub use reader_paid::{
    paid_reader_shell, purchased_chapters_page, purchased_chapters_page_with_reader,
};
pub(crate) mod book_card_parts;
mod public_catalog;
pub(crate) mod reader_toc_assets;
pub(crate) mod seo_head;
pub use public_catalog::{
    catalog, catalog_search_observed, home, home_observed, CatalogDisplay, CatalogPageQuery,
    PublicBookCard,
};
pub(crate) use public_catalog::{completed_section, day_popularity_section, low_exposure_section};
pub fn escape_html(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            _ => escaped.push(ch),
        }
    }
    escaped
}
pub fn layout(title: &str, description: &str, content: &str) -> Html<String> {
    layout_with_seo(title, description, content, seo_head::default_head())
}
/// Public homepage widget; all private page CSP rules remain unchanged.
pub(super) fn layout_with_support_widget(
    title: &str,
    description: &str,
    content: &str,
) -> Html<String> {
    let html = layout_with_seo(title, description, content, &seo_head::home_head());
    Html(html.0.replace(
        "</body>",
        "<script src=\"/assets/support-widget.js\" defer></script>\n</body>",
    ))
}
pub(crate) fn layout_with_seo(
    title: &str,
    description: &str,
    content: &str,
    seo_markup: &str,
) -> Html<String> {
    let html = include_str!("../templates/layout.html")
        .replace("<!--PAGE_TITLE-->", &escape_html(title))
        .replace("<!--PAGE_DESCRIPTION-->", &escape_html(description))
        .replace("<!--PAGE_SEO_HEAD-->", seo_markup)
        .replace("<!--PAGE_CONTENT-->", content);
    Html(site_theme::render(crate::header_nav::render(with_surprise_assets(html))))
}

// Keep the existing default-OFF discovery feature available on the public
// reader without reintroducing the global navigation or changing CSP.
fn with_surprise_assets(mut html: String) -> String {
    if crate::auth::surprise_http::enabled() {
        html = html
            .replace(
                "</head>",
                "<link rel=\"stylesheet\" href=\"/assets/surprise.css\">\n</head>",
            )
            .replace(
                "</body>",
                "<script src=\"/assets/surprise.js\" defer></script>\n</body>",
            );
    }
    html
}
/// The S0 demo and the PostgreSQL book view share exactly one page shell.
pub fn book_detail(book: &PublicBookCard) -> Html<String> {
    book_detail_body(book, None, None, false, None, false)
}
/// Public TOC: paid metadata can be listed but paid bodies are never fetched.
pub fn book_detail_with_chapters_cover(
    book: &tor_reading::services::PublicBookPage,
    limit: u16,
    has_cover: bool,
) -> Html<String> {
    book_detail_with_chapters_cover_internal(book, limit, has_cover, false)
}
fn book_detail_with_chapters_cover_internal(
    book: &tor_reading::services::PublicBookPage,
    limit: u16,
    has_cover: bool,
    batch_enabled: bool,
) -> Html<String> {
    let card = PublicBookCard {
        id: book.id,
        title: book.title.clone(),
        language: book.language.clone(),
        author_name: (!book.author_name.trim().is_empty()).then(|| book.author_name.clone()),
        genres: book.genres.clone(),
    };
    let mut items = String::new();
    if book.chapters.is_empty() {
        items.push_str("<p class=\"empty-state\">Опубликованных глав пока нет.</p>");
    } else {
        items.push_str("<div class=\"book-detail-v14__chapter-head\" aria-hidden=\"true\"><span>№</span><span>Название главы</span></div><ol class=\"chapter-toc__list\">");
        for chapter in &book.chapters {
            let title = escape_html(&chapter.title);
            if chapter.is_paid {
                write!(
                    items,
                    "<li class=\"chapter-toc__item chapter-toc__item--paid\" data-book-detail-chapter=\"{}\"><span class=\"book-detail-v14__number\">{}</span><a class=\"book-detail-v14__chapter-name\" href=\"/reader/{}\">{title}</a>",
                    chapter.id, chapter.number, chapter.id
                )
                .expect("writing String");
                write!(items, "<!--BOOK_OWNER_EDIT:paid:{}--></li>", chapter.id)
                    .expect("writing String");
            } else {
                write!(
                    items,
                    "<li class=\"chapter-toc__item\" data-book-detail-chapter=\"{}\"><span class=\"book-detail-v14__number\">{}</span><span class=\"book-detail-v14__chapter-name\">{title}</span><a class=\"ui-button ui-button--ghost ui-button--small book-detail-v14__read\" href=\"/reader/{}\" aria-label=\"Читать главу {}\">Читать</a>",
                    chapter.id, chapter.number, chapter.id, chapter.number
                )
                .expect("writing String");
                write!(items, "<!--BOOK_OWNER_EDIT:{}--></li>", chapter.id)
                    .expect("writing String");
            }
        }
        items.push_str("</ol>");
    }
    if let Some(cursor) = &book.next_cursor {
        write!(
            items,
            "<nav class=\"chapter-toc__more\" aria-label=\"Страницы оглавления\"><a class=\"button button--small\" href=\"/books/{}?limit={}&amp;after={}#chapters\">Следующие главы</a></nav>",
            book.id, limit, escape_html(cursor)
        )
        .expect("writing String");
    }
    let section = format!(
        "<section class=\"book-section-card chapter-toc\" id=\"chapters\" aria-labelledby=\"toc-title\"><div class=\"book-detail-v14__toc-tab\"><h2 class=\"book-section-card__title\" id=\"toc-title\">Главы</h2></div><!--BOOK_TOC_ITEMS_START-->{items}<!--BOOK_TOC_ITEMS_END--></section>"
    );
    // The CTA is only a chapter already verified as public and free by PgReader.
    // A paid TOC link only opens a public metadata paywall, never a grant.
    let first_free = book
        .chapters
        .iter()
        .find(|chapter| !chapter.is_paid)
        .map(|chapter| chapter.id);
    book_detail_body(
        &card,
        Some(&section),
        first_free,
        has_cover,
        Some(&book.description),
        batch_enabled
            && book
                .chapters
                .iter()
                .filter(|chapter| chapter.is_paid)
                .take(2)
                .count()
                == 2,
    )
}

/// F-05: two independent public indicators, copied from NEwBOO's
/// translation/work split. No personal pairwise rank appears in this card.
pub fn book_detail_with_chapters_cover_stars(
    book: &tor_reading::services::PublicBookPage,
    limit: u16,
    has_cover: bool,
    stars: &tor_recommendations::repositories::BookStars,
) -> Html<String> {
    book_detail_with_chapters_cover_stars_batch(book, limit, has_cover, stars, false)
}

pub fn book_detail_with_chapters_cover_stars_batch(
    book: &tor_reading::services::PublicBookPage,
    limit: u16,
    has_cover: bool,
    stars: &tor_recommendations::repositories::BookStars,
    batch_enabled: bool,
) -> Html<String> {
    let html = book_detail_with_chapters_cover_internal(book, limit, has_cover, batch_enabled);
    Html(
        html.0
            .replace("<!--BOOK_RATINGS-->", &book_star_strip(book.id, stars)),
    )
}

/// Book likes are independent of ratings, chapter thanks and purchases.
pub fn book_likes_strip(book_id: u64, count: i64) -> String {
    format!(
        "<section class=\"book-likes\" aria-label=\"Отметки «Нравится»\">\
         <span>Нравится: {count}</span>\
         <a class=\"text-link\" href=\"/books/{book_id}/like\">Отметить книгу</a>\
         </section>"
    )
}

fn book_star_strip(book_id: u64, stars: &tor_recommendations::repositories::BookStars) -> String {
    use tor_recommendations::repositories::StarTotal;
    // Empty aggregates must not occupy two large cards above the chapter list.
    // Keep the action discoverable and render the actual aggregate when voted.
    fn value(score: StarTotal, kind: &str, label: &str) -> String {
        let Some(number) = score.display_average() else {
            return String::new();
        };
        format!(
            "<div class=\"book-rating-summary__item book-rating-summary__item--{kind}\">
             <span class=\"book-rating-summary__glyph\" aria-hidden=\"true\">☆</span>
             <span class=\"book-rating-summary__name\">{label}</span>
             <strong class=\"book-rating-summary__value\" aria-label=\"{label}: {number} из 5\">{number}</strong>
             <span class=\"book-rating-summary__votes\">Голосов: {}</span></div>",
            score.votes
        )
    }
    let work = value(stars.work, "work", "Произведение");
    let translation = value(stars.translation, "translation", "Перевод");
    let empty_class = if work.is_empty() && translation.is_empty() {
        " book-rating-summary--empty"
    } else {
        ""
    };
    format!(
        "<section class=\"book-rating-summary{empty_class}\" aria-label=\"Оценки книги\">
         {work}{translation}
         <a class=\"book-rating-summary__action\" href=\"/me/books/{book_id}/rate\">
          Оценить произведение и перевод</a></section>",
    )
}

fn book_detail_body(
    book: &PublicBookCard,
    toc: Option<&str>,
    first_free: Option<u64>,
    has_cover: bool,
    published_description: Option<&str>,
    batch_enabled: bool,
) -> Html<String> {
    let title = escape_html(&book.title);
    let language = escape_html(match book.language.as_str() {
        "ru" => "Русский",
        "en" => "Английский",
        "zh" => "Китайский",
        "ko" => "Корейский",
        "ja" => "Японский",
        "vi" => "Вьетнамский",
        other => other,
    });
    let (description_html, meta_description) = match published_description {
        Some(raw) if !raw.trim().is_empty() => {
            let clean = raw.trim();
            let short = clean.split_whitespace().collect::<Vec<_>>().join(" ");
            (
                escape_html(clean).replace('\n', "<br>"),
                short.chars().take(180).collect::<String>(),
            )
        }
        Some(_) => (
            "Аннотация пока не добавлена.".to_owned(),
            format!("«{}» — опубликованная книга на Пандаолейт.", book.title),
        ),
        None => {
            let text = if toc.is_some() {
                "Откройте оглавление, чтобы читать доступные главы бесплатно. Платные главы не открываются без проверки прав."
            } else {
                "Карточка опубликованной книги. Оглавление и чтение глав появятся после подключения читалки."
            };
            (
                text.to_owned(),
                "Карточка книги в каталоге Пандаолейт.".to_owned(),
            )
        }
    };
    let action = if let Some(id) = first_free {
        format!("<a class=\"ui-button ui-button--primary\" href=\"/reader/{id}\">Начать чтение</a>")
    } else if toc.is_some() {
        "<a class=\"ui-button ui-button--primary\" href=\"#chapters\">Посмотреть главы</a>"
            .to_owned()
    } else {
        "<a class=\"ui-button ui-button--ghost\" href=\"/catalog\">Вернуться к книгам</a>"
            .to_owned()
    };
    let library_action = if toc.is_some() {
        format!(
            "<a class=\"ui-button ui-button--ghost book-hero-actions__library\" aria-label=\"Добавить в библиотеку\" href=\"/me/library/add/{}\">В библиотеку</a>",
            book.id
        )
    } else {
        String::new()
    };
    let mut credits = String::new();
    if let Some(author) = &book.author_name {
        write!(
            credits,
            "<span class=\"book-hero-card__credit\"><span class=\"book-hero-card__credit-label\">Автор</span>{}</span>",
            escape_html(author)
        )
        .expect("write author");
    }
    if !book.genres.is_empty() {
        write!(
            credits,
            "<span class=\"book-hero-card__credit\"><span class=\"book-hero-card__credit-label\">Жанры</span>{}</span>",
            escape_html(&book.genres.join(", "))
        )
        .expect("write genres");
    }
    let credits = if credits.is_empty() {
        String::new()
    } else {
        format!("<div class=\"book-hero-card__credits\">{credits}</div>")
    };
    let cover = if has_cover {
        format!(
            r#"<img class="book-cover-xl" src="/covers/{}/main.webp" alt="Обложка книги «{title}»" decoding="async" draggable="false">"#,
            book.id
        )
    } else {
        r#"<div class="book-cover-xl" aria-label="Обложка пока не загружена"><span>Нет обложки</span></div>"#
            .to_owned()
    };
    let discussion = if toc.is_some() {
        format!(
            "<section class=\"book-section-card\" aria-label=\"Комментарии\"><h2>Комментарии</h2><a class=\"text-link\" href=\"/books/{}/comments\">Читать и оставить комментарий</a> · <a class=\"text-link\" href=\"/books/{}/room\">Книжный чат</a></section>",
            book.id, book.id
        )
    } else {
        String::new()
    };
    let content = include_str!("../templates/book_detail.html")
        .replace("<!--BOOK_COVER-->", &cover)
        .replace("<!--BOOK_TITLE-->", &title)
        .replace("<!--BOOK_LANGUAGE-->", &language)
        .replace("<!--BOOK_DESCRIPTION-->", &description_html)
        .replace("<!--BOOK_CREDITS-->", &credits)
        .replace("<!--PRIMARY_ACTION-->", &action)
        .replace("<!--LIBRARY_ACTION-->", &library_action)
        .replace(
            "<!--BOOK_SHARE_ACTION-->",
            &format!(
                "<a class=\"ui-button ui-button--ghost\" href=\"/books/{}/share\">Посоветовать другу</a><a class=\"ui-button ui-button--ghost\" href=\"/books/{}/report\">Пожаловаться</a>",
                book.id, book.id
            ),
        )
        .replace(
            "<!--BOOK_REFERRAL_ACTION-->",
            &format!(
                "<a class=\"ui-button ui-button--ghost\" href=\"/me/referrals?book={}\">Поделиться книгой</a>",
                book.id
            ),
        )
        .replace(
            "<!--BATCH_PURCHASE_ACTION-->",
            &if batch_enabled {
                format!(
                    "<a class=\"ui-button ui-button--ghost\" href=\"/me/books/{}/buy-chapters\">Купить несколько глав</a>",
                    book.id
                )
            } else {
                String::new()
            },
        )
        .replace("<!--CHAPTERS-->", toc.unwrap_or(""))
        .replace("<!--BOOK_DISCUSSION-->", &discussion);
    // Keep the existing SEO policy; social previews do not enable indexing.
    let seo = seo_head::disabled_book_head(
        book.id,
        first_free.is_some(),
        &book.title,
        &meta_description,
        has_cover,
    );
    layout_with_seo(&book.title, &meta_description, &content, &seo)
}

#[allow(dead_code)]
pub fn reader(chapter: &tor_reading::services::PublicChapterPage) -> Html<String> {
    reader_with_login_link(chapter, None)
}

pub fn bookmark_prompt(book: &tor_reading::services::PublicBookPage, csrf: &str) -> Html<String> {
    let title = escape_html(&book.title);
    let token = escape_html(csrf);
    let html = format!(
        "<section class=\"section auth-section\"><div class=\"container\"><div class=\"auth-card\"><p class=\"eyebrow\">Личная библиотека</p><h1>Добавить книгу</h1><p>{title}</p><form method=\"post\" action=\"/me/library/{}/save\"><input type=\"hidden\" name=\"csrf_token\" value=\"{token}\"><button class=\"button\" type=\"submit\">Сохранить книгу</button></form><p><a href=\"/books/{}\">Вернуться к книге</a></p></div></div></section>",
        book.id, book.id
    );
    layout(
        "Добавить книгу",
        "Сохранить книгу в личной библиотеке.",
        &html,
    )
}
pub(crate) mod library;
pub use library::library_revision_cards;
pub use library::my_library_with_updates_and_layers_and_purchased_only_selected;
mod library_saved_free;
pub use library_saved_free::{
    saved_archive_list, saved_free_reader, saved_free_reader_with_paginated_toc,
};
pub(crate) use library_saved_free::{saved_free_reader_with_transport, SavedFreeTransport};

pub async fn stylesheet() -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "text/css; charset=utf-8"),
            (header::CACHE_CONTROL, "public, max-age=3600"),
        ],
        include_str!("../assets/site.css"),
    )
}

mod appearance;
pub(crate) mod site_theme;
/// Reviewed public asset handlers stay in this module for RIL guard auditing.
pub async fn newboo_stylesheet() -> impl IntoResponse {
    appearance::newboo_stylesheet().await
}
pub async fn appearance_script() -> impl IntoResponse {
    appearance::appearance_script().await
}

pub async fn home_order_script() -> impl IntoResponse {
    appearance::home_order_script().await
}

mod free_s3_assets;
pub async fn free_s3_progress_script() -> impl IntoResponse {
    free_s3_assets::free_s3_progress_script().await
}
pub async fn free_s3_reader_script() -> impl IntoResponse {
    free_s3_assets::free_s3_reader_script().await
}

pub async fn free_reader_script() -> impl IntoResponse {
    (
        [
            (
                header::CONTENT_TYPE,
                "application/javascript; charset=utf-8",
            ),
            (header::CACHE_CONTROL, "public, max-age=3600"),
        ],
        {
            static JS: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
                let mut js = String::from(include_str!("../assets/newboo-free-reader.js"));
                js.push('\n');
                js.push_str(include_str!("../assets/newboo-free-progress.js"));
                js.push('\n');
                reader_toc_assets::append(&mut js, include_str!("../assets/newboo-free-toc.js"));
                js.push('\n');
                js.push_str(include_str!("../assets/newboo-free-issues.js"));
                js.push('\n');
                js.push_str(include_str!("../assets/newboo-free-comments.js"));
                js
            });
            JS.as_str()
        },
    )
}

/// Public static runtime only; no signed URL or scoped key is embedded here.
pub async fn paid_reader_script() -> impl IntoResponse {
    (
        [
            (
                header::CONTENT_TYPE,
                "application/javascript; charset=utf-8",
            ),
            (header::CACHE_CONTROL, "public, max-age=3600"),
        ],
        {
            static JS: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
                let mut js = String::from(include_str!("../assets/newboo-paid-reader.mjs"));
                js.push('\n');
                js.push_str(include_str!("../assets/newboo-paid-source.mjs"));
                js.push('\n');
                reader_toc_assets::append(&mut js, include_str!("../assets/newboo-paid-toc.js"));
                js
            });
            JS.as_str()
        },
    )
}

/// Same-origin safe UI for D-authorized immutable paid discussions.
pub async fn paid_comments_script() -> impl IntoResponse {
    (
        [
            (
                header::CONTENT_TYPE,
                "application/javascript; charset=utf-8",
            ),
            (header::CACHE_CONTROL, "public, max-age=3600"),
        ],
        include_str!("../assets/paid-comments.mjs"),
    )
}

/// Local cover-selection preview, based on NEwBOO book-settings.js.
pub async fn cover_picker_script() -> impl IntoResponse {
    (
        [
            (
                header::CONTENT_TYPE,
                "application/javascript; charset=utf-8",
            ),
            (header::CACHE_CONTROL, "public, max-age=3600"),
        ],
        include_str!("../assets/newboo-cover-picker.js"),
    )
}

pub async fn brand_logo() -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "image/png"),
            (header::CACHE_CONTROL, "public, max-age=86400"),
        ],
        include_bytes!("../assets/brand/pandaolate-header.png").as_slice(),
    )
}

pub async fn brand_logo_dark() -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "image/png"),
            (header::CACHE_CONTROL, "public, max-age=86400"),
        ],
        include_bytes!("../assets/brand/pandaolate-header-dark.png").as_slice(),
    )
}

pub fn inactive_account_page(title: &str) -> impl IntoResponse + use<> {
    ([(header::CACHE_CONTROL, "no-store")],
     layout(title, "Аккаунты пока недоступны.", "<section class=\"section auth-section\"><div class=\"container\"><div class=\"auth-card\"><p class=\"eyebrow\">Профиль читателя</p><h1>Аккаунты пока не открыты</h1><p class=\"page-description\">Вход и регистрация будут доступны после завершения проверки безопасности и подключения постоянной базы данных. Сейчас каталог можно просматривать без аккаунта.</p><a class=\"button\" href=\"/catalog\">Перейти в каталог</a></div></div></section>"))
}

#[cfg(test)]
use public_catalog::catalog_search;

#[cfg(test)]
pub fn book_detail_with_chapters(
    book: &tor_reading::services::PublicBookPage,
    limit: u16,
) -> Html<String> {
    book_detail_with_chapters_cover(book, limit, false)
}

#[cfg(test)]
mod tests;
#[cfg(test)]
#[path = "pages/ui12_book_secondary_tests.rs"]
mod ui12_book_secondary_tests;

mod profile_settings;
pub use profile_settings::profile_settings;
mod notification_settings;
pub use notification_settings::delivery_preferences_page;

mod password_reset;
pub use password_reset::{reset_confirm_form, reset_request_form};
