//! Saved edition index: reader-owned metadata in the common library shell.
use crate::pages::{escape_html, library};
use axum::response::Html;
use std::fmt::Write;

/// Chapter navigation is actor-scoped metadata. Both choices are displayed
/// when a reader owns two distinct immutable editions of the same chapter.
pub fn saved_archive_list(
    book_id: i64,
    page: &tor_reading::services::library::SavedArchivePage,
    paid_reader_available: bool,
) -> Html<String> {
    let mut rows = String::new();
    for item in &page.items {
        let title = escape_html(&item.chapter_title);
        let mut choices = String::new();
        if let Some(version_no) = item.saved_free_version_no {
            write!(
                choices,
                "<a href=\"/me/library/saved/{}\">Сохранённая бесплатная редакция {version_no}</a>",
                item.chapter_id
            )
            .expect("free archive link");
        }
        if let Some(paid) = &item.purchased {
            if !choices.is_empty() {
                choices.push_str(" · ");
            }
            if paid_reader_available {
                write!(
                    choices,
                    "<a href=\"/read/paid/{}?purchase_id={}\">Купленная редакция {}</a>",
                    item.chapter_id, paid.purchase_id, paid.version_no
                )
                .expect("paid archive link");
            } else {
                write!(
                    choices,
                    "<span>Купленная редакция {} — чтение временно недоступно</span>",
                    paid.version_no
                )
                .expect("paid archive unavailable");
            }
        }
        write!(
            rows,
            "<li class=\"library-archive-row\"><h2>Глава {}. {title}</h2><p class=\"library-card__place\">{choices}</p></li>",
            item.chapter_no
        )
        .expect("archive chapter row");
    }
    let next = page
        .next_cursor
        .map(|number| {
            format!(
                "<p><a href=\"/me/library/{book_id}/saved?after={number}\">Следующие главы</a></p>"
            )
        })
        .unwrap_or_default();
    let content = if rows.is_empty() {
        let empty = library::empty_state(
            "Сохранённых глав пока нет",
            "Сейчас нет доступных ранее сохранённых или купленных редакций.",
            "/me/library",
            "Вернуться в библиотеку",
        );
        format!("{empty}{next}")
    } else {
        format!(
            r#"<p class="library-share-note">Здесь перечислены только ваши закреплённые бесплатные редакции и купленные редакции с действующим правом чтения. Новые версии и главы автоматически не открываются.</p>
            <ul class="library-archive-list">{rows}</ul>{next}
            <p><a href="/me/library">Вернуться в библиотеку</a></p>"#
        )
    };
    library::secondary_page(
        "Мои сохранённые главы",
        "Личная библиотека, архив бесплатных и купленных редакций.",
        "archive",
        &content,
        (
            paid_reader_available,
            crate::product_defaults::enabled("TOR_LAYER_PAGES_ENABLED"),
        ),
        None,
    )
}
