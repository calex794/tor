//! Owner-only adjacent chapter links, shared by every editor storage mode.
use super::*;

/// Navigation is decoration of an already authorized editor, not an access grant.
pub(super) async fn decorate(
    state: &AuthorChapterState,
    actor: i64,
    book: i64,
    chapter: i64,
    headers: &HeaderMap,
    html: axum::response::Html<String>,
) -> axum::response::Html<String> {
    let navigation = if let Some(token) = state.cookies.session_token(headers) {
        state
            .authoring
            .owned_editor_navigation(
                actor,
                book,
                chapter,
                &session_token_digest(&token),
                state.paid_author.is_some(),
            )
            .await
            .ok()
    } else {
        None
    };
    crate::author_chapter_pages::with_editor_navigation(html, book, navigation)
}
