//! AUTH-READ: preview-only native page. Never use the full reader template.
use super::{escape_html, reader_shell};
use axum::response::Html;
use tor_reading::services::GuestChapterExcerpt;

pub(crate) fn guest_chapter(excerpt: &GuestChapterExcerpt) -> Html<String> {
    let text = if excerpt.text.trim().is_empty() {
        "<p>Полный текст доступен после входа.</p>".to_owned()
    } else {
        let mut text = String::new();
        for paragraph in excerpt
            .text
            .split("\n\n")
            .filter(|paragraph| !paragraph.trim().is_empty())
        {
            text.push_str("<p>");
            text.push_str(&escape_html(paragraph).replace('\n', "<br>"));
            text.push_str("</p>");
        }
        text
    };
    let html = include_str!("../../templates/reader_guest.html")
        .replace("<!--BOOK_ID-->", &excerpt.book_id.to_string())
        .replace("<!--CHAPTER_ID-->", &excerpt.chapter_id.to_string())
        .replace("<!--BOOK_TITLE-->", &escape_html(&excerpt.book_title))
        .replace("<!--CHAPTER_TITLE-->", &escape_html(&excerpt.chapter_title))
        .replace("<!--GUEST_TEXT-->", &text);
    reader_shell::render(
        &excerpt.chapter_title,
        "Ознакомительный фрагмент главы.",
        &crate::header_nav::render(html),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(text: &str) -> String {
        guest_chapter(&GuestChapterExcerpt {
            book_id: 17,
            chapter_id: 23,
            version_id: 987654321,
            policy_revision: 7654321,
            book_title: "<Book>".to_owned(),
            chapter_title: "Chapter & title".to_owned(),
            text: text.to_owned(),
        })
        .0
    }

    #[test]
    fn guest_preview_is_escaped_plain_text_without_full_reader_capabilities() {
        let html = page("Первая строка\n\n**literal** <script>alert(1)</script> & text");
        assert!(html.contains("reader-standalone"));
        assert!(!html.contains("site-header"));
        assert!(!html.contains("site-footer"));
        assert!(html.contains("<p>Первая строка</p>"));
        assert!(html.contains("**literal** &lt;script&gt;alert(1)&lt;/script&gt; &amp; text"));
        assert!(html.contains("&lt;Book&gt;"));
        assert!(html.contains("Chapter &amp; title"));
        assert!(html.contains("href=\"/login?next=/reader/23\""));
        assert!(html.contains("href=\"/books/17\""));
        assert!(html.contains("name=\"robots\" content=\"noindex, nofollow\""));
        for forbidden in [
            "data-free-reader",
            "data-free-s3-",
            "data-free-progress-",
            "data-md-start",
            "free-grant",
            "free-pack-source",
            "free-source-plan",
            "/assets/free-reader.js",
            "/assets/free-s3-reader.js",
            "/reader/23/thanks",
            "987654321",
            "7654321",
            "<script>alert(1)</script>",
        ] {
            assert!(!html.contains(forbidden), "guest page leaked {forbidden}");
        }
    }

    #[test]
    fn guest_paragraphs_preserve_newlines_and_skip_blank_paragraphs() {
        let html = page("A\nB\n\n  \n\nC & <D>");
        assert!(html.contains("<p>A<br>B</p><p>C &amp; &lt;D&gt;</p>"));
    }

    #[test]
    fn missing_projection_still_renders_login_without_loader() {
        let html = page("");
        assert!(html.contains("Полный текст доступен после входа."));
        assert!(html.contains("href=\"/login?next=/reader/23\""));
        assert!(!html.contains("Загружаем текст главы"));
        assert!(!html.contains("data-free-s3-"));
    }
}
