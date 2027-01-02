//! Direct pending-removal Book uses the canonical Book template, without
//! public discovery, sharing or promotion decorations.
use axum::response::Html;
use tor_reading::services::PublicBookPage;

fn remove_between(html: &mut String, start: &str, end: &str, keep_end: bool) {
    if let Some(from) = html.find(start)
        && let Some(offset) = html[from..].find(end)
    {
        let to = from + offset + if keep_end { 0 } else { end.len() };
        html.replace_range(from..to, "");
    }
}

pub(crate) fn render(book: &PublicBookPage, limit: u16, batch_enabled: bool) -> Html<String> {
    let mut html =
        super::book_detail_with_chapters_cover_internal(book, limit, false, batch_enabled);
    html.0 = html.0.replace(
        "<!--BOOK_STATE_NOTICE-->",
        r#"<section id="book-state" class="book-section-card" aria-label="Состояние книги"><h2 class="book-section-card__title">Книга ожидает удаления</h2><p>Заявка рассматривается модерацией.</p></section>"#,
    );
    remove_between(
        &mut html.0,
        "<!--BOOK_PUBLIC_SIDEBAR_START-->",
        "<!--BOOK_PUBLIC_SIDEBAR_END-->",
        false,
    );
    remove_between(
        &mut html.0,
        r#"<div class="book-hero-secondary-actions""#,
        "<!--BOOK_COLLECTIONS-->",
        true,
    );
    remove_between(
        &mut html.0,
        r#"<nav class="book-detail-v14__section-links""#,
        "</nav>",
        false,
    );
    html = super::seo_head::remove_social_from_head(html);
    html.0 = html.0.replace(
        r#"<meta name="robots" content="noindex,follow">"#,
        super::seo_head::default_head(),
    );
    html.0 = html.0.replace(
        r#"<meta name="robots" content="noindex,nofollow">"#,
        super::seo_head::default_head(),
    );
    html
}
