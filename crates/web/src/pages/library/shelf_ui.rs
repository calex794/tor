//! Native controls for explicit private shelf labels; no independent SQL.
use super::{book_art, deletion_notice, escape_html};
use crate::pages::public_catalog::encode_search_term;
use std::fmt::Write;
use tor_reading::services::library::{
    shelf::{ShelfFilter, ShelfPage, ShelfPreference, ShelfState},
    SavedBookPage,
};

#[derive(Clone, Copy)]
pub(super) struct ShelfView<'a> {
    pub page: &'a ShelfPage,
    pub filter: &'a ShelfFilter,
    pub limit: u16,
}

/// Encode validated, actor-local filters for HTML href attributes.
pub(crate) fn filter_suffix(filter: &ShelfFilter, limit: u16) -> String {
    let mut suffix = String::new();
    if !filter.term().is_empty() {
        write!(suffix, "&amp;shelf_q={}", encode_search_term(filter.term()))
            .expect("write shelf query");
    }
    if let Some(state) = filter.state() {
        write!(suffix, "&amp;shelf_state={}", state.as_str()).expect("write shelf state");
    }
    if filter.favorite_only() {
        suffix.push_str("&amp;shelf_favorite=1");
    }
    if limit != 30 {
        write!(suffix, "&amp;limit={limit}").expect("write shelf page size");
    }
    suffix
}

fn state_options(state: Option<ShelfState>, empty_label: &str) -> String {
    let mut options = format!("<option value=\"\">{empty_label}</option>");
    for choice in ShelfState::ALL {
        let selected = if state == Some(choice) {
            " selected"
        } else {
            ""
        };
        write!(
            options,
            "<option value=\"{}\"{selected}>{}</option>",
            choice.as_str(),
            choice.label()
        )
        .expect("write shelf state option");
    }
    options
}

pub(super) fn filter_form(shelf: ShelfView<'_>) -> String {
    let query = escape_html(shelf.filter.term());
    let options = state_options(shelf.filter.state(), "Все статусы");
    let checked = if shelf.filter.favorite_only() {
        " checked"
    } else {
        ""
    };
    let count = shelf.page.books.items.len();
    let more = if shelf.page.books.next_cursor.is_some() {
        " · Есть ещё"
    } else {
        ""
    };
    let limit = if shelf.limit == 30 {
        String::new()
    } else {
        format!(
            "<input type=\"hidden\" name=\"limit\" value=\"{}\">",
            shelf.limit
        )
    };
    format!(
        r#"<form class="library-v10__shelf-filter" method="get" action="/me/library" aria-label="Фильтры сохранённых книг">
        <input type="hidden" name="view" value="saved">{limit}
        <label>Поиск в библиотеке<input type="search" name="shelf_q" maxlength="80" value="{query}" placeholder="Название книги"></label>
        <label>Личный статус<select name="shelf_state">{options}</select></label>
        <label class="library-v10__check"><input type="checkbox" name="shelf_favorite" value="1"{checked}> Только избранное</label>
        <div class="library-v10__filter-actions"><button class="button button--small" type="submit">Найти</button><a href="/me/library?view=saved">Сбросить</a></div>
        <p class="library-v10__page-count">Показано на странице: {count}{more}</p></form>"#
    )
}

pub(super) fn preference_form(book_id: i64, preference: ShelfPreference, csrf: &str) -> String {
    let options = state_options(preference.state, "Не выбран");
    let checked = if preference.favorite { " checked" } else { "" };
    let csrf = escape_html(csrf);
    format!(
        r#"<form class="library-v10__preferences" method="post" action="/me/library/{book_id}/preferences">
        <input type="hidden" name="csrf_token" value="{csrf}">
        <label>Личный статус<select name="reading_state">{options}</select></label>
        <label class="library-v10__check"><input type="checkbox" name="favorite" value="1"{checked}> Избранное</label>
        <button class="button button--small" type="submit">Сохранить статус</button></form>"#
    )
}

pub(super) fn saved_cards(
    saved: &SavedBookPage,
    shelf: Option<ShelfView<'_>>,
    csrf: &str,
    confirmed_covers: Option<&std::collections::HashSet<u64>>,
) -> String {
    let filtered = shelf.is_some_and(|shelf| shelf.filter.is_active());
    let token = escape_html(csrf);
    let mut saved_html = String::new();
    if saved.items.is_empty() {
        if filtered {
            saved_html.push_str("<div class=\"library-placeholder\"><h2>Нет книг по заданным фильтрам</h2><p>Измените условия поиска или откройте все сохранённые книги.</p></div>");
        } else {
            saved_html.push_str("<div class=\"library-placeholder\"><h2>Пока нет сохранённых книг</h2><p>Добавьте книгу в личную библиотеку из каталога.</p><a class=\"button button--small\" href=\"/catalog\">Открыть каталог</a></div>");
        }
    } else {
        for book in &saved.items {
            let title = escape_html(&book.title);
            // A saved Book is still present after ordinary deletion.
            // Its public detail URL is gone; use only the private pinned reader.
            let state = deletion_notice(book.ordinary_deleted, book.pending_deletion);
            let title_view = if book.ordinary_deleted {
                format!("<h3>{title}</h3>")
            } else {
                format!("<h3><a href=\"/books/{}\">{title}</a></h3>", book.book_id)
            };
            let art = book_art(
                book.book_id,
                !book.ordinary_deleted && !book.pending_deletion,
                confirmed_covers,
            );
            let preferences = shelf.map_or_else(String::new, |shelf| {
                shelf
                    .page
                    .preferences
                    .get(&book.book_id)
                    .map_or_else(String::new, |preference| {
                        preference_form(book.book_id, *preference, csrf)
                    })
            });
            write!(
                saved_html,
                "<article class=\"library-shelf-card\">{art}<div class=\"library-shelf-card__body\">{title_view}{state}<a href=\"/me/library/{}/saved\">Сохранённые главы</a>{preferences}</div><form method=\"post\" action=\"/me/library/{}/remove\"><input type=\"hidden\" name=\"csrf_token\" value=\"{token}\"><button class=\"library-remove\" type=\"submit\">Убрать из библиотеки</button></form></article>",
                book.book_id, book.book_id
            )
            .expect("writing saved book");
        }
    }
    if let Some(after) = saved.next_cursor {
        let suffix = shelf.map_or_else(String::new, |shelf| {
            filter_suffix(shelf.filter, shelf.limit)
        });
        write!(
            saved_html,
            "<p class=\"library-cursor\"><a href=\"/me/library?after={after}&amp;view=saved{suffix}\">Другие сохранённые книги</a></p>"
        )
        .expect("writing library cursor");
    }
    saved_html
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_controls_preserve_literal_query_and_manual_preferences() {
        let filter = ShelfFilter::parse(Some("A&<x>"), Some("paused"), Some("1")).unwrap();
        assert_eq!(
            filter_suffix(&filter, 10),
            "&amp;shelf_q=A%26%3Cx%3E&amp;shelf_state=paused&amp;shelf_favorite=1&amp;limit=10"
        );
        let page = ShelfPage {
            books: SavedBookPage {
                items: Vec::new(),
                next_cursor: None,
            },
            preferences: Default::default(),
        };
        let html = filter_form(ShelfView {
            page: &page,
            filter: &filter,
            limit: 10,
        });
        assert!(html.contains("value=\"A&amp;&lt;x&gt;\""));
        assert!(html.contains("value=\"paused\" selected"));
        assert!(html.contains("name=\"shelf_favorite\" value=\"1\" checked"));
        assert!(html.contains("Показано на странице: 0"));
        let form = preference_form(
            7,
            ShelfPreference {
                state: Some(ShelfState::Read),
                favorite: true,
            },
            "\"<&",
        );
        assert!(form.contains("action=\"/me/library/7/preferences\""));
        assert!(form.contains("value=\"read\" selected"));
        assert!(form.contains("name=\"favorite\" value=\"1\" checked"));
        assert!(form.contains("&quot;&lt;&amp;"));
        assert!(!form.contains("<script"));
    }
}
