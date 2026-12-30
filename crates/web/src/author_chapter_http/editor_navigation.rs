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
    editor: (&str, i64),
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
    let html = crate::author_chapter_pages::with_editor_navigation(html, book, navigation);
    let status = state
        .authoring
        .owned_republication_state(actor, book, chapter)
        .await
        .ok()
        .flatten()
        .filter(|status| status.revision == editor.1);
    let Some(status) = status else {
        return html;
    };
    let ready = if status.pending {
        state
            .authoring
            .owned_queue_head(actor, book)
            .await
            .ok()
            .flatten()
            .is_some_and(|first| {
                first.chapter_id == chapter
                    && first.revision == status.revision
                    && first.version_id == Some(status.version_id)
                    && (!first.paid || state.paid_author.is_some())
            })
    } else {
        false
    };
    with_republication_control(html, book, chapter, editor.0, &status, ready)
}

fn with_republication_control(
    mut html: axum::response::Html<String>,
    book: i64,
    chapter: i64,
    csrf: &str,
    status: &tor_books::repositories::postgres::book_delayed_schedule::RepublicationState,
    ready: bool,
) -> axum::response::Html<String> {
    let csrf = crate::pages::escape_html(csrf);
    let title = crate::pages::escape_html(&status.title);
    let revision = status.revision;
    let version = status.version_id;
    let action = if status.pending {
        html.0 = html.0.replace(
            &format!(
                r#"<a class="author-chapter-view-link" href="/reader/{chapter}" title="Открыть главу для чтения">{title}</a>"#
            ),
            &title,
        );
        html.0 = html.0.replace(
            r#"<p class="ui-page-header__text">Опубликовано</p>"#,
            r#"<p class="ui-page-header__text">В отложке</p>"#,
        );
        if ready {
            r#"<button class="ui-button" type="submit">Выпустить главу</button>"#
        } else {
            r#"<p>Глава в отложке. Ручной выпуск доступен только для первой подготовленной главы очереди.</p>"#
        }
    } else {
        r#"<input type="hidden" name="return_to_delay" value="1"><button class="ui-button" type="submit">Поставить в отложку</button>"#
    };
    let control = format!(
        r#"<form class="author-editor__actions" method="post" action="/me/books/{book}/chapters/{chapter}/release">
<input type="hidden" name="csrf_token" value="{csrf}">
<input type="hidden" name="expected_revision" value="{revision}">
<input type="hidden" name="version_id" value="{version}">{action}</form>"#
    );
    html.0 = html.0.replace("<!--REPUBLICATION_CONTROL-->", &control);
    html
}

#[cfg(test)]
mod tests {
    use super::*;
    use tor_books::repositories::postgres::book_delayed_schedule::RepublicationState;

    #[test]
    fn repeat_delay_control_uses_exact_edition_and_escapes_csrf() {
        let shell = || axum::response::Html("<!--REPUBLICATION_CONTROL-->".to_owned());
        let mut status = RepublicationState {
            title: "Test".to_owned(),
            revision: 3,
            version_id: 7,
            pending: false,
        };
        let hide = with_republication_control(shell(), 1, 2, "<csrf>", &status, false).0;
        assert!(hide.contains("Поставить в отложку"));
        assert!(hide.contains(r#"name="return_to_delay" value="1""#));
        assert!(hide.contains(r#"name="expected_revision" value="3""#));
        assert!(hide.contains(r#"name="version_id" value="7""#));
        assert!(hide.contains("&lt;csrf&gt;"));
        status.pending = true;
        let release = with_republication_control(shell(), 1, 2, "<csrf>", &status, true).0;
        assert!(release.contains("Выпустить главу"));
        assert!(!release.contains("return_to_delay"));
        let blocked = with_republication_control(shell(), 1, 2, "<csrf>", &status, false).0;
        assert!(!blocked.contains("type=\"submit\""));
    }
}
