//! Shared book properties navigation and the moderated cover pane.
use super::{escape_html, layout, OwnedBook};
use axum::response::Html;

fn cover_status(latest_job: Option<&str>) -> &'static str {
    match latest_job {
        Some("pending") => "Обложка ожидает обработки.",
        Some("running") | Some("ready") => "Обложка обрабатывается.",
        Some("done") | Some("moderation_pending") => "Обложка обработана и ожидает модератора.",
        Some("moderation_approved") => "Обложка одобрена модератором.",
        Some("moderation_rejected") => "Модератор отклонил обложку. Загрузите другой файл.",
        Some("moderation_superseded") => "Ожидание решения по новой обложке.",
        Some("moderation_legacy") => "Обложка опубликована до введения модерации.",
        Some("superseded") => "Обложка заменена более новой версией.",
        Some("dead") => "Ошибка обработки обложки. Загрузите другой файл.",
        _ => "Обложка ещё не загружена.",
    }
}
/// BOOK-PROPERTIES-V1: common navigation for the index and the cover pane.
pub(crate) fn book_properties_navigation(
    id: i64,
    cover_enabled: bool,
    cover_active: bool,
) -> String {
    let prefix = if cover_active {
        format!("/me/books/{id}/settings")
    } else {
        String::new()
    };
    let cover = if cover_enabled {
        format!("/me/books/{id}/settings/covers")
    } else {
        format!("{prefix}#bp-cover")
    };
    let current = if cover_active {
        r#" aria-current="page""#
    } else {
        ""
    };
    format!(
        r##"<nav class="bp-index" aria-label="Свойства книги">
<a href="{prefix}#bp-main">Основное</a><a href="{prefix}#bp-origin">Оригинал и связи</a>
<a href="{cover}"{current}>Обложка</a><a href="{prefix}#bp-access">Доступ и цены</a>
<a href="{prefix}#bp-release">Публикация</a><a href="{prefix}#bp-team">Команда и права</a>
<a href="{prefix}#bp-status">Статус и удаление</a></nav>"##
    )
}

/// BOOK-PROPERTIES-V1 cover pane; one real moderated upload slot.
pub fn cover_settings(
    book: &OwnedBook,
    csrf: &str,
    latest_job: Option<&str>,
    current_public_cover: bool,
) -> Html<String> {
    let title = escape_html(&book.title);
    let image = if current_public_cover {
        format!(
            r#"<img class="book-cover-picker__image" src="/covers/{}/main.webp" alt="Обложка книги «{title}»" loading="lazy" data-cover-picker-image>"#,
            book.id
        )
    } else {
        r#"<img class="book-cover-picker__image" alt="Предварительный просмотр выбранной обложки" data-cover-picker-image hidden>"#
            .to_owned()
    };
    let nav_path = format!("/me/books/{}/settings/covers", book.id);
    let navigation = crate::pages::account_navigation(&nav_path, csrf);
    let html = include_str!("../../templates/author_cover_settings.html")
        .replace("<!--ACCOUNT_NAVIGATION-->", &navigation)
        .replace(
            "<!--PROPERTIES_NAVIGATION-->",
            &book_properties_navigation(book.id, true, true),
        )
        .replace("<!--BOOK_TITLE-->", &title)
        .replace("<!--BOOK_ID-->", &book.id.to_string())
        .replace("<!--CSRF_TOKEN-->", &escape_html(csrf))
        .replace("<!--COVER_STATUS-->", cover_status(latest_job))
        .replace("<!--COVER_IMAGE-->", &image)
        .replace(
            "<!--PLACEHOLDER_HIDDEN-->",
            if current_public_cover { "hidden" } else { "" },
        )
        .replace(
            "<!--CURRENT_COVER_STATE-->",
            if current_public_cover {
                "Текущая обложка доступна читателям."
            } else {
                "Нет доступной читателям обложки."
            },
        )
        .replace(
            "<!--FILE_LABEL-->",
            if current_public_cover {
                "Текущая обложка"
            } else {
                "Файл не выбран"
            },
        );
    layout("Свойства книги", "Изменение обложки своей книги.", &html)
}
