//! Shared moderated cover form embedded in the book properties page.
use super::{escape_html, OwnedBook};

fn cover_status(latest_job: Option<&str>) -> &'static str {
    match latest_job {
        Some("pending") => "Обложка ожидает обработки.",
        Some("running") | Some("ready") => "Обложка обрабатывается.",
        Some("done") | Some("moderation_pending") => "Обложка обработана и ожидает модератора.",
        Some("moderation_approved") => "Обложка одобрена модератором.",
        Some("moderation_rejected") => "Модератор отклонил обложку. Загрузите другой файл.",
        Some("moderation_superseded") => "Ожидание решения по новой обложке.",
        Some("moderation_withdrawn") => "Обложка снята модератором.",
        Some("moderation_legacy") => "Обложка опубликована до введения модерации.",
        Some("superseded") => "Обложка заменена более новой версией.",
        Some("dead") => "Ошибка обработки обложки. Загрузите другой файл.",
        _ => "",
    }
}
/// BOOK-PROPERTIES-V1 cover pane; one real moderated upload slot.
pub(crate) fn cover_form(
    book: &OwnedBook,
    csrf: &str,
    latest_job: Option<&str>,
    has_preview: bool,
) -> String {
    let title = escape_html(&book.title);
    let image = if has_preview {
        format!(
            r#"<img class="book-cover-picker__image" src="/me/books/{}/cover/main.webp" alt="Обложка книги «{title}»" loading="lazy" data-cover-picker-image>"#,
            book.id
        )
    } else {
        r#"<img class="book-cover-picker__image" alt="Предварительный просмотр выбранной обложки" data-cover-picker-image hidden>"#
            .to_owned()
    };
    include_str!("../../templates/author_cover_settings.html")
        .replace("<!--BOOK_ID-->", &book.id.to_string())
        .replace("<!--CSRF_TOKEN-->", &escape_html(csrf))
        .replace("<!--COVER_STATUS-->", cover_status(latest_job))
        .replace("<!--COVER_IMAGE-->", &image)
        .replace(
            "<!--PLACEHOLDER_HIDDEN-->",
            if has_preview { "hidden" } else { "" },
        )
        .replace("<!--FILE_LABEL-->", "")
}
