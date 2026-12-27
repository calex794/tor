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

// Public reading keeps the existing guest login dialog and explicitly
// enabled discovery experiment. Private/paid/guest-fragment shells do not
// acquire any additional scripts, and the original response CSP still applies.
pub(super) fn public_with_head(
    title: &str,
    description: &str,
    content: &str,
    head: &str,
) -> Html<String> {
    let Html(html) = with_head(title, description, content, head);
    let dialog = crate::header_nav::render("<!--HEADER_AUTH_DIALOG-->".to_owned());
    let html = html.replacen("</body>", &format!("{dialog}\n</body>"), 1);
    Html(super::surprise_assets::with_surprise_assets(html))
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

/// Repeat exactly the same server-authorized adjacent destinations. A missing
/// neighbour leaves its grid track vacant. Only the bottom can complete a read.
pub(super) fn navigation(previous: &str, next: &str, paid: bool) -> (String, String) {
    if previous.is_empty() && next.is_empty() {
        return (String::new(), String::new());
    }
    let marker = if paid { " data-paid-chapter-nav" } else { "" };
    (
        format!(
            r#"<nav class="chapter-navigation" data-reader-nav="top" aria-label="Главы над текстом">{previous}{next}</nav>"#
        ),
        format!(
            r#"<nav class="chapter-navigation" data-reader-nav="bottom"{marker} aria-label="Главы под текстом">{previous}{next}</nav>"#
        ),
    )
}
