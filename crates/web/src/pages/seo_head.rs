//! SEO-04a / SOCIAL-PREVIEW-01: render metadata for authorized public pages.
//! F decides indexability. H only escapes approved content and emits HTML.
//! Do not activate SEO mode until real B/C and Shadow ownership facts are wired.
use super::escape_html;
use std::fmt::Write;
use tor_search::{
    domain::{
        seo::{SeoBookFacts, SeoBookView, SeoDecision, SeoMode, SeoPage, SeoSite, SeoVisibility},
        seo_urls::{BookUrl, CatalogTopic, TrustedSeoOrigin},
    },
    services::seo::SeoPolicy,
};

pub(super) fn default_head() -> &'static str {
    // No SEO policy is connected to arbitrary/private pages: fail closed.
    // Preserve the H-11 error-page contract with exactly one robots tag.
    "<meta name=\"robots\" content=\"noindex, nofollow\">"
}

// Social metadata is independent of indexing and never trusts Host headers.
// Only authorized public pages call these renderers.
const SITE_ORIGIN: &str = "https://pandaolate.ru";
const BRAND_IMAGE: &str = "https://pandaolate.ru/assets/brand/social-preview.png";

fn social_image(cover_book_id: Option<u64>) -> String {
    let cover = cover_book_id
        .filter(|id| *id > 0)
        .map(|id| format!("/covers/{id}/main.webp"));
    image_head(cover.as_deref())
}

// Paths are built exclusively from authorized numeric IDs and fixed variants.
fn image_head(cover: Option<&str>) -> String {
    let (url, mime, card, dimensions, alt) = match cover {
        Some(path) => (
            format!("{SITE_ORIGIN}{path}"),
            "image/webp",
            "summary",
            "",
            "Обложка",
        ),
        None => (
            BRAND_IMAGE.to_owned(),
            "image/png",
            "summary_large_image",
            "\n<meta property=\"og:image:width\" content=\"1200\">\n<meta property=\"og:image:height\" content=\"630\">",
            "Пандаолейт — книги и переводы онлайн",
        ),
    };
    format!(
        "\n<meta property=\"og:site_name\" content=\"Пандаолейт\">\n\
         <meta property=\"og:locale\" content=\"ru_RU\">\n\
         <meta property=\"og:image\" content=\"{url}\">\n\
         <meta property=\"og:image:type\" content=\"{mime}\">\n\
         <meta property=\"og:image:alt\" content=\"{alt}\">{dimensions}\n\
         <meta name=\"twitter:card\" content=\"{card}\">\n\
         <meta name=\"twitter:image\" content=\"{url}\">\n\
         <meta name=\"twitter:image:alt\" content=\"{alt}\">"
    )
}

fn social_text(kind: &str, title: &str, description: &str) -> String {
    let title = escape_html(&compact(title, 180));
    let description = escape_html(&compact(description, 200));
    format!(
        "\n<meta property=\"og:type\" content=\"{kind}\">\n\
         <meta property=\"og:title\" content=\"{title}\">\n\
         <meta property=\"og:description\" content=\"{description}\">\n\
         <meta name=\"twitter:title\" content=\"{title}\">\n\
         <meta name=\"twitter:description\" content=\"{description}\">"
    )
}

/// Only fixed public paths (or a validated numeric collection ID).
/// No canonical tag or change to the existing robots policy.
fn website_head(title: &str, description: &str, path: &str, cover: Option<u64>) -> String {
    format!(
        "{}{}{}\n<meta property=\"og:url\" content=\"{SITE_ORIGIN}{path}\">",
        default_head(),
        social_text("website", title, description),
        social_image(cover),
    )
}

pub(super) fn home_head() -> String {
    website_head(
        "Пандаолейт — книги и переводы онлайн",
        "Читайте книги, новеллы и переводы онлайн. Находите новые произведения и следите за обновлениями любимых книг.",
        "/",
        None,
    )
}

pub(super) fn catalog_head(description: &str) -> String {
    website_head("Каталог книг — Пандаолейт", description, "/catalog", None)
}

pub(super) fn catalog_topic_head(
    topic: &CatalogTopic,
    title: &str,
    description: &str,
    decision: &SeoDecision,
    origin: Option<&TrustedSeoOrigin>,
) -> String {
    let path = topic.path();
    let Some(origin) = origin.filter(|_| {
        decision.indexable() && decision.canonical_path.as_deref() == Some(path.as_str())
    }) else {
        return default_head().to_owned();
    };
    let canonical = origin.catalog_topic_url(topic);
    let schema = crate::seo_http::structured::graph("CollectionPage", title, &canonical, None);
    let url = escape_html(&canonical);
    format!(
        "<meta name=\"robots\" content=\"index,follow\">\n<link rel=\"canonical\" href=\"{url}\">{}{}\n<meta property=\"og:url\" content=\"{url}\">{schema}",
        social_text("website", title, description),
        social_image(None),
    )
}

pub(crate) fn collection_head(
    id: u64,
    title: &str,
    description: &str,
    cover: Option<u64>,
) -> String {
    website_head(title, description, &format!("/collections/{id}"), cover)
}

pub(crate) fn collections_index_head() -> String {
    website_head(
        "Подборки книг — Пандаолейт",
        "Публичные тематические подборки произведений.",
        "/collections",
        None,
    )
}

pub(crate) fn profile_head(name: &str, handle: Option<&str>) -> String {
    let title = format!("{name} — Пандаолейт");
    let description = "Публичный профиль участника, его книги и подборки.";
    let path = if let Some(handle) =
        handle.filter(|h| super::book_detail_presentation::public_handle(h))
    {
        Some(format!("/users/by-handle/{handle}"))
    } else if !name.is_empty() && !matches!(name, "." | "..") && !name.contains(['/', '\\']) {
        Some(format!(
            "/users/{}",
            super::public_catalog::encode_search_term(name)
        ))
    } else {
        None
    };
    match path {
        Some(path) => website_head(&title, description, &path, None),
        None => format!(
            "{}{}{}",
            default_head(),
            social_text("website", &title, description),
            social_image(None),
        ),
    }
}

/// Call only with the storefront projection for an anonymous visitor.
pub(super) fn layer_head(
    id: u64,
    title: &str,
    selected_book: Option<u64>,
    has_approved_cover: bool,
) -> String {
    let cover = selected_book
        .filter(|book| *book > 0)
        .map(|book| format!("/covers/{book}/card.webp"))
        .or_else(|| has_approved_cover.then(|| format!("/layers/{id}/cover/main.webp")));
    format!(
        "{}{}{}\n<meta property=\"og:url\" content=\"{SITE_ORIGIN}/layers/{id}\">",
        default_head(),
        social_text("website", title, "Пакет доступа к книгам на Пандаолейт."),
        image_head(cover.as_deref()),
    )
}

pub(crate) fn discussion_head(book_id: u64, title: &str) -> String {
    website_head(
        &format!("Обсуждение книги «{title}»"),
        "Комментарии читателей к произведению на Пандаолейт.",
        &format!("/books/{book_id}/comments"),
        None,
    )
}

/// Only anonymous-visible title metadata; never the excerpt, paid body,
/// price, entitlement or any session-specific information.
pub(crate) fn chapter_preview_head(id: u64, book: &str, title: &str, paid: bool) -> String {
    let book = compact(book, 120);
    let description = if paid {
        format!("Платная глава книги «{book}». Для чтения необходим доступ.")
    } else {
        format!("Глава книги «{book}». Полный текст доступен после входа.")
    };
    format!(
        "{}{}{}\n<meta property=\"og:url\" content=\"{SITE_ORIGIN}/reader/{id}\">",
        default_head(),
        social_text("article", title, &description),
        social_image(None),
    )
}

/// Replace the single default marker inside the server-owned head only.
/// Do not change body HTML, cache headers or the indexing decision.
pub(crate) fn attach_preview(
    mut html: axum::response::Html<String>,
    preview: &str,
) -> axum::response::Html<String> {
    let Some((head, _)) = html.0.split_once("</head>") else {
        return html;
    };
    if head.matches(default_head()).count() != 1
        || head.contains("property=\"og:")
        || head.contains("name=\"twitter:")
    {
        return html;
    }
    let Some(start) = head.find(default_head()) else {
        return html;
    };
    html.0
        .replace_range(start..start + default_head().len(), preview);
    html
}

/// Suppress rich metadata on non-BASIC books; keep the original robots tag,
/// ordinary page title and body for the authorized viewer.
pub(super) fn remove_social_from_head(
    mut html: axum::response::Html<String>,
) -> axum::response::Html<String> {
    if let Some((head, _)) = html.0.split_once("</head>") {
        let end = head.len();
        let safe: String = head
            .split_inclusive('\n')
            .filter(|line| {
                let line = line.trim_start();
                !line.starts_with("<meta property=\"og:")
                    && !line.starts_with("<meta name=\"twitter:")
            })
            .collect();
        html.0.replace_range(..end, &safe);
    }
    html
}

/// A book's visible title and description come only from the already authorized
/// public B/C page. No caller-supplied Host/Forwarded header is accepted here.
pub(super) fn disabled_book_head(
    book_id: u64,
    has_public_free_chapter: bool,
    title: &str,
    description: &str,
    has_cover: bool,
) -> String {
    let decision = SeoPolicy::new(SeoSite::Pandaolate, SeoMode::Disabled).decide(SeoPage::Book {
        book: SeoBookFacts {
            book_id,
            visibility: SeoVisibility::AnonymousPublic,
            has_public_content: has_public_free_chapter,
            // Placeholder cannot accidentally enable indexing: mode is
            // hard-disabled until verified owner and pilot facts are added.
            index_owner: SeoSite::Pandaolate,
            shadow_enabled: false,
            pilot_approved: false,
        },
        view: SeoBookView::Canonical,
    });
    render_book_head(
        title,
        description,
        &decision,
        None,
        has_cover.then_some(book_id),
    )
}

fn compact(value: &str, max_chars: usize) -> String {
    value
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(max_chars)
        .collect()
}

/// A reusable renderer for eventual, explicitly reviewed Public/Pilot modes.
/// Canonical and og:url require BOTH an F-approved canonical path and a trusted
/// HTTPS origin. Absent either, retain noindex and omit the canonical/og:url.
fn render_book_head(
    title: &str,
    description: &str,
    decision: &SeoDecision,
    origin: Option<&TrustedSeoOrigin>,
    cover: Option<u64>,
) -> String {
    // A positive SEO decision is not enough to index a page: a trusted
    // absolute canonical URL is mandatory. Never infer it from Host headers.
    let trusted_url = decision
        .canonical_path
        .as_deref()
        .filter(|_| decision.indexable())
        .and_then(BookUrl::from_exact_path)
        .zip(origin)
        .map(|(book, origin)| escape_html(&origin.book_url(book)));
    let robots = if decision.indexable() && trusted_url.is_none() {
        "noindex,nofollow"
    } else {
        decision.robots.meta()
    };
    let mut html = format!("<meta name=\"robots\" content=\"{robots}\">");
    html.push_str(&social_text("book", title, description));
    html.push_str(&social_image(cover));
    if let Some(url) = trusted_url {
        write!(
            html,
            "\n<link rel=\"canonical\" href=\"{url}\">\
             \n<meta property=\"og:url\" content=\"{url}\">"
        )
        .expect("write safe canonical");
    }
    html
}

/// Metadata for the anonymous-public free reader only. This renderer does
/// not decide chapter indexability, disclose the body, or trust request hosts.
pub(super) fn disabled_chapter_head(
    book_title: &str,
    chapter_title: &str,
    version_no: i32,
) -> String {
    let book = compact(book_title, 120);
    let description = format!("Бесплатная глава книги «{book}». Версия {version_no}.");
    format!(
        "{}{}{}",
        default_head(),
        social_text(
            "article",
            &format!("{chapter_title} — {book}"),
            &description
        ),
        social_image(None),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seo_05_free_chapter_metadata_is_safe_and_never_indexable() {
        let html = disabled_chapter_head("<script>Книга</script>", "\" onload=\"evil", 2);
        assert_eq!(html.matches("name=\"robots\"").count(), 1);
        assert!(html.contains("name=\"robots\" content=\"noindex, nofollow\""));
        assert!(html.contains("property=\"og:type\" content=\"article\""));
        assert!(html.contains("Версия 2"));
        assert!(html.contains("&lt;script&gt;"));
        assert!(html.contains("&quot;"));
        assert!(!html.contains("<script>"));
        assert!(!html.contains("onload=\"evil"));
        assert!(!html.contains("rel=\"canonical\""));
        assert!(!html.contains("property=\"og:url\""));
    }

    fn public_decision(id: u64) -> SeoDecision {
        SeoPolicy::new(SeoSite::Pandaolate, SeoMode::Public).decide(SeoPage::Book {
            book: SeoBookFacts {
                book_id: id,
                visibility: SeoVisibility::AnonymousPublic,
                has_public_content: true,
                index_owner: SeoSite::Pandaolate,
                shadow_enabled: false,
                pilot_approved: false,
            },
            view: SeoBookView::Canonical,
        })
    }

    #[test]
    fn seo_04_authorized_canonical_uses_only_trusted_https_origin() {
        let origin = TrustedSeoOrigin::from_config("https://pandaolate.ru").unwrap();
        let html = render_book_head(
            "Название",
            "Описание",
            &public_decision(42),
            Some(&origin),
            None,
        );
        assert_eq!(html.matches("rel=\"canonical\"").count(), 1);
        assert_eq!(html.matches("property=\"og:url\"").count(), 1);
        assert!(html.contains("https://pandaolate.ru/books/42"));
        assert!(!html.contains("http://"));
        assert!(TrustedSeoOrigin::from_config("https://pandaolate.ru@evil.example").is_none());
    }

    #[test]
    fn seo_04_untrusted_title_and_description_are_escaped() {
        let text = "\" onmouseover=\"evil\"><script>alert(1)</script>";
        let html = render_book_head(text, text, &public_decision(42), None, None);
        assert!(html.contains("&quot;"));
        assert!(html.contains("&lt;script&gt;"));
        assert!(!html.contains("<script>"));
        assert!(!html.contains("onmouseover=\"evil"));
        assert!(!html.contains("rel=\"canonical\""));
    }

    #[test]
    fn seo_04_live_book_pages_keep_indexing_disabled() {
        let html = disabled_book_head(7, true, "Книга", "Открытый текст", true);
        assert!(html.contains("noindex,follow"));
        assert!(!html.contains("rel=\"canonical\""));
        assert!(!html.contains("property=\"og:url\""));
        let no_free = disabled_book_head(7, false, "Книга", "", false);
        assert!(no_free.contains("noindex,nofollow"));
    }

    #[test]
    fn seo_04_positive_policy_without_trusted_origin_stays_noindex() {
        let html = render_book_head("Название", "Описание", &public_decision(42), None, None);
        assert!(html.contains("name=\"robots\" content=\"noindex,nofollow\""));
        assert!(!html.contains("rel=\"canonical\""));
        assert!(!html.contains("property=\"og:url\""));
    }

    #[test]
    fn seo_04_full_book_html_has_safe_metadata_and_one_robots_tag() {
        let html = super::super::book_detail(&super::super::PublicBookCard {
            id: 42,
            title: "<script>private?</script>".to_owned(),
            language: "ru".to_owned(),
            author_name: None,
            genres: Vec::new(),
        })
        .0;
        assert_eq!(html.matches("name=\"robots\"").count(), 1);
        assert!(html.contains("name=\"robots\" content=\"noindex,nofollow\""));
        assert!(html.contains("property=\"og:title\""));
        assert!(html.contains("&lt;script&gt;private?&lt;/script&gt;"));
        assert!(!html.contains("<script>private?</script>"));
        assert!(!html.contains("rel=\"canonical\""));
    }

    #[test]
    fn seo_04_shared_layout_inserts_exactly_one_robots_tag() {
        let html = super::super::layout("Личный кабинет", "Описание", "<h1>Тест</h1>").0;
        assert_eq!(html.matches("name=\"robots\"").count(), 1);
        assert!(html.contains("noindex, nofollow"));
        assert!(!html.contains("rel=\"canonical\""));
        assert!(!html.contains("PAGE_SEO_HEAD"));
        assert!(!html.contains("property=\"og:"));
        assert!(!html.contains("name=\"twitter:"));
    }

    #[test]
    fn social_preview_home_and_catalog_render_complete_public_cards() {
        for (page, path) in [
            (super::super::home(&[]).0, "/"),
            (super::super::catalog(&[]).0, "/catalog"),
        ] {
            let head = page.split_once("</head>").unwrap().0;
            assert_eq!(head.matches("name=\"robots\"").count(), 1);
            assert!(head.contains(default_head()));
            assert!(!head.contains("rel=\"canonical\""));
            for key in [
                "type",
                "title",
                "description",
                "image",
                "site_name",
                "locale",
                "url",
            ] {
                assert_eq!(head.matches(&format!("property=\"og:{key}\"")).count(), 1);
            }
            assert!(head.contains(&format!("content=\"{SITE_ORIGIN}{path}\"")));
            assert!(head.contains(BRAND_IMAGE));
            assert!(head.contains("summary_large_image"));
            assert!(head.contains("property=\"og:image:width\" content=\"1200\""));
            assert!(head.contains("property=\"og:image:height\" content=\"630\""));
        }
    }

    #[test]
    fn social_preview_book_cover_is_selected_only_when_verified() {
        let covered = disabled_book_head(42, true, "Книга", "Описание", true);
        let fallback = disabled_book_head(42, true, "Книга", "Описание", false);
        assert!(covered.contains("https://pandaolate.ru/covers/42/main.webp"));
        assert!(!covered.contains(BRAND_IMAGE));
        assert!(fallback.contains(BRAND_IMAGE));
        assert!(!fallback.contains("/covers/42/"));
        assert_eq!(covered.matches("name=\"twitter:card\"").count(), 1);
        assert_eq!(fallback.matches("name=\"twitter:card\"").count(), 1);
    }

    #[test]
    fn social_preview_additional_public_pages_have_safe_cards() {
        let profile = profile_head("Имя \" &", Some("reader_1"));
        assert!(profile.contains("https://pandaolate.ru/users/by-handle/reader_1"));
        assert!(profile.contains("&quot; &amp;"));
        let named = profile_head("Имя #1", None);
        assert!(named.contains("/users/%D0%98%D0%BC%D1%8F%20%231"));
        let unsafe_path = profile_head("../private", None);
        assert!(!unsafe_path.contains("property=\"og:url\""));
        let layer = layer_head(8, "Пакет", Some(42), true);
        assert!(layer.contains("/covers/42/card.webp"));
        let own_cover = layer_head(8, "Пакет", None, true);
        assert!(own_cover.contains("/layers/8/cover/main.webp"));
        assert!(layer_head(8, "Пакет", None, false).contains(BRAND_IMAGE));
        assert!(collections_index_head().contains("https://pandaolate.ru/collections"));
        assert!(discussion_head(42, "Книга").contains("/books/42/comments"));
        for paid in [true, false] {
            let head = chapter_preview_head(5, "Книга", "Глава", paid);
            assert!(head.contains("/reader/5"));
            assert!(head.contains(BRAND_IMAGE));
            assert!(head.contains(default_head()));
            assert!(!head.contains("rel=\"canonical\""));
        }
    }

    #[test]
    fn social_preview_head_operations_do_not_touch_body_or_duplicate_tags() {
        let body = "<p>Body sentinel</p>";
        let page = super::super::layout("Test", "Test", body);
        let page = attach_preview(page, &discussion_head(42, "Книга"));
        let duplicate = attach_preview(page, &discussion_head(42, "Another"));
        assert_eq!(duplicate.0.matches("property=\"og:title\"").count(), 1);
        assert!(!duplicate.0.contains("Another"));
        let stripped = remove_social_from_head(duplicate);
        let head = stripped.0.split_once("</head>").unwrap().0;
        assert!(!head.contains("property=\"og:"));
        assert!(!head.contains("name=\"twitter:"));
        assert!(head.contains(default_head()));
        assert!(stripped.0.contains(body));
    }

    #[test]
    fn social_preview_public_collection_escapes_text_and_uses_fixed_url() {
        let head = collection_head(9, "<script>title</script>", "\" bad", Some(42));
        assert!(head.contains("&lt;script&gt;title&lt;/script&gt;"));
        assert!(head.contains("&quot; bad"));
        assert!(!head.contains("<script>"));
        assert!(head.contains("https://pandaolate.ru/collections/9"));
        assert!(head.contains("https://pandaolate.ru/covers/42/main.webp"));
        assert!(head.contains(default_head()));
    }
}
