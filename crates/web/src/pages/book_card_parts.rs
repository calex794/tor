//! Shared, presentation-only card covers. Callers retain their existing
//! visibility, authorization, cover availability and fallback policies.

/// Keep the decimal identity of both public u64 and repository i64 book IDs.
/// This renderer neither validates identities nor decides image access.
fn card_image(book_id: i128, prevent_drag: bool) -> String {
    let drag = if prevent_drag {
        r#" draggable="false""#
    } else {
        ""
    };
    format!(
        r#"<img src="/covers/{book_id}/card.webp" alt="" loading="lazy" decoding="async"{drag}>"#
    )
}

/// Shared public catalogue and chapter-end mini-card visual, including the
/// existing compact/shelf placeholder. The recommendation caller deliberately
/// retains its current image-request behavior.
pub(crate) fn mini_cover(book_id: impl Into<i128>, has_cover: bool) -> String {
    let content = if has_cover {
        card_image(book_id.into(), true)
    } else {
        "<span>Нет обложки</span>".to_owned()
    };
    format!(r#"<div class="book-mini-card__cover book-shimmer">{content}</div>"#)
}

/// Owner-only navigation around an existing cover or placeholder.
/// The caller supplies the authorized book and the live upload feature flag.
/// This never grants access to the editor or adds an image request.
pub(crate) fn owner_cover_action(
    book_id: i64,
    title: &str,
    has_cover: bool,
    uploads_enabled: bool,
    preview: String,
) -> String {
    if !uploads_enabled {
        return preview;
    }
    let action = if has_cover {
        "Изменить обложку"
    } else {
        "Добавить обложку"
    };
    let label = crate::pages::escape_html(&format!("{action} книги «{title}»"));
    let icon = if has_cover {
        r#"<path d="M4 20h4L20 8l-4-4L4 16v4zM14 6l4 4"/>"#
    } else {
        r#"<path d="M12 5v14M5 12h14"/>"#
    };
    format!(
        r#"<a class="owner-cover-action" href="/me/books/{book_id}/settings#bp-cover" aria-label="{label}" title="{label}">{preview}<span class="owner-cover-action__icon" aria-hidden="true"><svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" focusable="false">{icon}</svg></span></a>"#
    )
}

/// Server-only slot in the homepage cover. The bounded metadata projection
/// fills it after allocation; no client-supplied identity or HTML.
pub(crate) fn mini_home_cover(book_id: impl Into<i128>, has_cover: bool) -> String {
    let id = book_id.into();
    let cover = mini_cover(id, has_cover);
    match cover.strip_suffix("</div>") {
        Some(content) => format!("{content}<!--HOME_CARD_META:{id}--></div>"),
        None => cover,
    }
}

/// Private library wrapper and eligibility are owned by the library caller.
pub(super) fn library_cover_image(book_id: i64) -> String {
    card_image(book_id.into(), false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mini_cover_preserves_exact_public_markup_and_placeholder() {
        assert_eq!(
            mini_cover(12_u64, true),
            r#"<div class="book-mini-card__cover book-shimmer"><img src="/covers/12/card.webp" alt="" loading="lazy" decoding="async" draggable="false"></div>"#
        );
        assert_eq!(mini_cover(12_i64, true), mini_cover(12_u64, true));
        assert_eq!(
            mini_cover(12_u64, false),
            r#"<div class="book-mini-card__cover book-shimmer"><span>Нет обложки</span></div>"#
        );
        assert!(mini_cover(u64::MAX, true).contains("/covers/18446744073709551615/card.webp"));
    }

    #[test]
    fn owner_cover_navigation_is_feature_scoped_and_escapes_title() {
        let preview = mini_cover(42, true);
        assert_eq!(
            owner_cover_action(42, "Book", true, false, preview.clone()),
            preview
        );
        let html = owner_cover_action(42, "<script>title</script>", true, true, preview);
        assert!(html.contains(r#"href="/me/books/42/settings#bp-cover""#));
        assert!(html.contains("Изменить обложку книги «&lt;script&gt;title&lt;/script&gt;»"));
        assert!(!html.contains("<script>"));
        assert!(html.contains("src=\"/covers/42/card.webp\""));
        let empty = owner_cover_action(42, "Book", false, true, mini_cover(42, false));
        assert!(empty.contains("Добавить обложку книги «Book»"));
        assert!(!empty.contains("<img "));
    }

    #[test]
    fn library_cover_preserves_existing_drag_and_accessibility_markup() {
        assert_eq!(
            library_cover_image(42),
            r#"<img src="/covers/42/card.webp" alt="" loading="lazy" decoding="async">"#
        );
    }
}
