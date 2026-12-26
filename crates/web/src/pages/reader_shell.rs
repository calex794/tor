//! Presentation only. Callers must authorize and prepare the body first.
use super::{escape_html, seo_head};
use axum::response::Html;

pub(crate) fn render(title: &str, description: &str, content: &str) -> Html<String> {
    with_head(title, description, content, seo_head::default_head())
}

pub(super) fn with_head(title: &str, description: &str, content: &str, head: &str) -> Html<String> {
    Html(
        include_str!("../../templates/reader_layout.html")
            .replace("<!--PAGE_TITLE-->", &escape_html(title))
            .replace("<!--PAGE_DESCRIPTION-->", &escape_html(description))
            .replace("<!--PAGE_SEO_HEAD-->", head)
            .replace(
                "<!--READER_SETTINGS-->",
                include_str!("../../templates/reader_settings.html"),
            )
            .replace("<!--PAGE_CONTENT-->", content)
            .replace(
                "<!--READER_DISPLAY_ACTIONS-->",
                include_str!("../../templates/reader_display_actions.html"),
            ),
    )
}

pub(super) fn free_controls(book: u64, chapter: Option<u64>, title: &str) -> String {
    include_str!("../../templates/reader_controls.html")
        .replace("<!--BOOK_ID-->", &book.to_string())
        .replace(
            "<!--CHAPTER_ID-->",
            &chapter.map_or_else(String::new, |id| id.to_string()),
        )
        .replace("<!--BOOK_TITLE-->", &escape_html(title))
}
