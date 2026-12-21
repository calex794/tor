//! Shared private library cards for the deduplicated direct-book projection.
use super::{book_art, escape_html};
use std::{collections::HashSet, fmt::Write};
use tor_reading::services::library::all_books::AllLibraryBookPage;

pub(crate) fn all_books_cards(page: Option<&AllLibraryBookPage>, covers: &HashSet<u64>) -> String {
    let mut html = String::from(
        r#"<section class="library-pane" aria-labelledby="library-all-heading">
        <div class="library-pane-head"><h2 id="library-all-heading">Все книги библиотеки</h2></div>
        <p>Сохранённые книги, позиции чтения, завершённые главы и покупки глав. Пакеты доступа — в отдельном разделе.</p>
        <div class="library-history-list">"#,
    );
    match page {
        None => html.push_str(r#"<p class="library-placeholder">Список временно недоступен.</p>"#),
        Some(page) if page.items.is_empty() => {
            html.push_str(r#"<p class="library-placeholder">Книг пока нет.</p>"#)
        }
        Some(page) => {
            write!(
                html,
                r#"<p class="library-v10__page-count">Показано на странице: {}</p>"#,
                page.items.len()
            )
            .expect("write library count");
            for item in &page.items {
                let title = escape_html(&item.title);
                let heading = if item.ordinary_deleted {
                    title
                } else {
                    format!(r#"<a href="/books/{}">{title}</a>"#, item.book_id)
                };
                let labels = [
                    (item.saved, "Сохранено"),
                    (item.positioned, "Есть позиция чтения"),
                    (item.completed, "Есть прочитанные главы"),
                    (item.purchased, "Есть купленные главы"),
                    (item.pending_deletion, "Ожидает удаления"),
                    (item.ordinary_deleted, "Удалена"),
                ]
                .into_iter()
                .filter_map(|(present, label)| present.then_some(label))
                .collect::<Vec<_>>()
                .join(" · ");
                let art = book_art(
                    item.book_id,
                    !item.ordinary_deleted && !item.pending_deletion,
                    Some(covers),
                );
                let meta = super::card_metadata::marker(
                    item.book_id,
                    !item.ordinary_deleted && !item.pending_deletion,
                    false,
                );
                write!(
                    html,
                    r#"<article class="library-history-card">{art}<div><h3>{heading}</h3>{meta}<p>{labels}</p></div></article>"#
                )
                .expect("write library book");
            }
            if let Some(before) = page.next_before {
                write!(
                    html,
                    r#"<p class="library-cursor"><a href="/me/library?view=all&amp;all_before={before}">Другие книги</a></p>"#
                )
                .expect("write library cursor");
            }
        }
    }
    html.push_str("</div></section>");
    html
}

#[cfg(test)]
mod tests {
    use super::*;
    use tor_reading::services::library::all_books::AllLibraryBook;

    #[test]
    fn deleted_books_do_not_link_to_public_page() {
        let page = AllLibraryBookPage {
            items: vec![AllLibraryBook {
                book_id: 7,
                title: "<script>".to_owned(),
                saved: true,
                positioned: false,
                completed: true,
                purchased: false,
                pending_deletion: false,
                ordinary_deleted: true,
            }],
            next_before: Some(7),
        };
        let html = all_books_cards(Some(&page), &HashSet::from([7]));
        assert!(html.contains("&lt;script&gt;"));
        assert!(!html.contains("<script>"));
        assert!(!html.contains("/books/7"));
        assert!(html.contains("all_before=7"));
        assert!(html.contains("Есть прочитанные главы"));
        assert!(!html.contains("/covers/7/card.webp"));
        assert!(html.contains("library-book-art__glyph"));
        assert!(all_books_cards(None, &HashSet::new()).contains("временно недоступен"));
    }

    #[test]
    fn all_books_only_renders_confirmed_public_covers() {
        let mut page = AllLibraryBookPage {
            items: vec![AllLibraryBook {
                book_id: 7,
                title: "Книга".to_owned(),
                saved: true,
                positioned: false,
                completed: false,
                purchased: false,
                pending_deletion: false,
                ordinary_deleted: false,
            }],
            next_before: None,
        };
        let covers = HashSet::from([7]);
        assert!(all_books_cards(Some(&page), &covers).contains("/covers/7/card.webp"));
        assert!(!all_books_cards(Some(&page), &HashSet::new()).contains("/covers/7/card.webp"));
        page.items[0].pending_deletion = true;
        assert!(!all_books_cards(Some(&page), &covers).contains("/covers/7/card.webp"));
    }
}
