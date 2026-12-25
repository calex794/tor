//! SEO-04a / SOCIAL-PREVIEW-01: render metadata for authorized public pages.
//! F decides indexability. H only escapes approved content and emits HTML.
//! Do not activate SEO mode until real B/C and Shadow ownership facts are wired.
use super::escape_html;
use std::fmt::Write;
use tor_search::{
    domain::{
        seo::{SeoBookFacts, SeoBookView, SeoDecision, SeoMode, SeoPage, SeoSite, SeoVisibility},
        seo_urls::{BookUrl, TrustedSeoOrigin},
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
    let (url, mime, card, dimensions, alt) = match cover_book_id.filter(|id| *id > 0) {
        Some(id) => (
            format!("{SITE_ORIGIN}/covers/{id}/main.webp"),
            "image/webp",
            "summary",
            "",
            "Обложка книги",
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

pub(crate) fn collection_head(
    id: u64,
    title: &str,
    description: &str,
    cover: Option<u64>,
) -> String {
    website_head(title, description, &format!("/collections/{id}"), cover)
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
        social_text("article", chapter_title, &description),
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
