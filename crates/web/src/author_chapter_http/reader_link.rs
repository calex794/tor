//! Optional chapter-title shortcut for the verified owner of an open reader.
use axum::response::Html;
use tor_books::repositories::postgres::PgAuthoring;

pub(crate) async fn decorate(
    authoring: PgAuthoring,
    actor: i64,
    (book, chapter): (i64, i64),
    html: Html<String>,
) -> Html<String> {
    if authoring
        .can_open_published_chapter_editor(actor, book, chapter)
        .await
        .unwrap_or(false)
    {
        crate::pages::reader_shell::with_owner_editor_link(html, book, chapter)
    } else {
        html
    }
}
