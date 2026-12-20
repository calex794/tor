//! Signed-in reading library and book/creator-follow release feed.
use super::{book_card_parts::library_cover_image, escape_html, private_account_layout as layout};
use axum::response::Html;
use std::fmt::Write;
use tor_reading::services::library::shelf::{ShelfFilter, ShelfPage};

mod shelf_ui;
pub(crate) use shelf_ui::filter_suffix as library_shelf_filter_suffix;
use shelf_ui::ShelfView;

/// Canonical private resume target shared by Library and Account Home.
/// This is navigation only: the target reader rechecks actor, live age,
/// deletion and immutable edition policy before returning any chapter text.
pub(super) fn reading_destination(
    item: &tor_reading::services::progress::ContinueReading,
) -> String {
    if item.archived_saved {
        let anchor = if item.block_index > 0 {
            "#saved-resume"
        } else {
            ""
        };
        format!("/me/library/saved/{}{anchor}", item.chapter_id)
    } else {
        let anchor = if item.block_index > 0 {
            format!("#p-{}", item.block_index)
        } else {
            String::new() // a changed edition cannot use a stale text anchor
        };
        format!("/read/{}{}", item.chapter_id, anchor)
    }
}

pub fn my_library_with_updates_and_layers_and_purchased_only_selected(
    items: &[tor_reading::services::progress::ContinueReading],
    saved: &tor_reading::services::library::SavedBookPage,
    csrf: &str,
    availability: (bool, bool),
    checkout_enabled: bool,
    updates_and_owned: (
        &tor_reading::repositories::follow_updates::FollowedReleasePage,
        &[tor_commerce::services::reader_views::ReadablePurchaseLink],
    ),
    purchased_and_view: (
        &tor_reading::services::library::PurchasedOnlyBookPage,
        Option<&str>,
        Option<&std::collections::HashSet<u64>>,
    ),
) -> Html<String> {
    render_library(
        items,
        (saved, None),
        csrf,
        availability,
        checkout_enabled,
        updates_and_owned,
        purchased_and_view,
    )
}

pub(crate) fn my_library_with_shelf(
    items: &[tor_reading::services::progress::ContinueReading],
    shelf: (&ShelfPage, &ShelfFilter, u16),
    csrf: &str,
    availability: (bool, bool),
    checkout_enabled: bool,
    updates_and_owned: (
        &tor_reading::repositories::follow_updates::FollowedReleasePage,
        &[tor_commerce::services::reader_views::ReadablePurchaseLink],
    ),
    purchased_and_view: (
        &tor_reading::services::library::PurchasedOnlyBookPage,
        Option<&str>,
        Option<&std::collections::HashSet<u64>>,
    ),
) -> Html<String> {
    let (page, filter, limit) = shelf;
    render_library(
        items,
        (&page.books, Some(ShelfView { page, filter, limit })),
        csrf,
        availability,
        checkout_enabled,
        updates_and_owned,
        purchased_and_view,
    )
}

fn render_library(
    items: &[tor_reading::services::progress::ContinueReading],
    saved: (&tor_reading::services::library::SavedBookPage, Option<ShelfView<'_>>),
    csrf: &str,
    availability: (bool, bool),
    checkout_enabled: bool,
    updates_and_owned: (
        &tor_reading::repositories::follow_updates::FollowedReleasePage,
        &[tor_commerce::services::reader_views::ReadablePurchaseLink],
    ),
    purchased_and_view: (
        &tor_reading::services::library::PurchasedOnlyBookPage,
        Option<&str>,
        Option<&std::collections::HashSet<u64>>,
    ),
) -> Html<String> {
    let (purchased_only, view, confirmed_covers) = purchased_and_view;
    let (updates, owned) = updates_and_owned;
    let (purchased_available, layers_available) = availability;
    let updates_html = update_cards(
        updates,
        checkout_enabled,
        purchased_available,
        owned,
        csrf,
        confirmed_covers,
    );
    let purchased_only_html =
        purchase_only_book_cards(purchased_only, purchased_available, confirmed_covers);
    my_library_inner(
        items,
        saved,
        csrf,
        (purchased_available, layers_available),
        &updates_html,
        &purchased_only_html,
        (!updates.items.is_empty(), view, confirmed_covers),
    )
}

/// Never request a missing cover. Private/withdrawn books must not expose a public image.
fn book_art(
    book_id: i64,
    public_visible: bool,
    confirmed_covers: Option<&std::collections::HashSet<u64>>,
) -> String {
    let confirmed =
        confirmed_covers.is_none_or(|ids| u64::try_from(book_id).is_ok_and(|id| ids.contains(&id)));
    let image = if public_visible && book_id > 0 && confirmed {
        library_cover_image(book_id)
    } else {
        String::new()
    };
    format!("<div class=\"library-book-art\" aria-hidden=\"true\"><span class=\"library-book-art__spine\"></span><span class=\"library-book-art__glyph\">✦</span>{image}</div>")
}

/// Shared saved/purchased label; ordinary deletion has priority.
fn deletion_notice(ordinary_deleted: bool, pending_deletion: bool) -> &'static str {
    if ordinary_deleted {
        "<p class=\"library-card__place\" role=\"status\">Удалена</p>"
    } else if pending_deletion {
        "<p class=\"library-card__place\" role=\"status\">Ожидает удаления</p>"
    } else {
        ""
    }
}

fn purchase_only_book_cards(
    page: &tor_reading::services::library::PurchasedOnlyBookPage,
    paid_reader_available: bool,
    confirmed_covers: Option<&std::collections::HashSet<u64>>,
) -> String {
    if page.items.is_empty() {
        return String::new();
    }
    let mut cards = String::new();
    for book in &page.items {
        let title = escape_html(&book.title);
        let status = deletion_notice(book.ordinary_deleted, book.pending_deletion);
        let navigation = if paid_reader_available {
            format!(
                "<p><a href=\"/me/library/{}/saved\">Купленные главы</a></p>",
                book.book_id
            )
        } else {
            "<p>Купленные главы — чтение временно недоступно</p>".to_owned()
        };
        let art = book_art(
            book.book_id,
            !book.ordinary_deleted && !book.pending_deletion,
            confirmed_covers,
        );
        write!(
            cards,
            "<article class=\"library-shelf-card\">{art}<div class=\"library-shelf-card__body\"><h3>{title}</h3>{status}{navigation}</div></article>"
        )
        .expect("write purchased-only book");
    }
    let next = page
        .next_cursor
        .map(|id| {
            format!(
                "<p><a href=\"/me/library?purchased_after={id}\">Другие книги с покупками</a></p>"
            )
        })
        .unwrap_or_default();
    format!(
        "<section class=\"section\" aria-label=\"Книги с покупками\">\
         <h2>Книги с покупками</h2>\
         <p>Ваши оплаченные главы остаются в библиотеке независимо от закладок.</p>\
         <div class=\"library-books-grid\">{cards}</div>{next}</section>"
    )
}

fn my_library_inner(
    items: &[tor_reading::services::progress::ContinueReading],
    saved: (&tor_reading::services::library::SavedBookPage, Option<ShelfView<'_>>),
    csrf: &str,
    availability: (bool, bool),
    updates_html: &str,
    purchased_only_html: &str,
    selection: (bool, Option<&str>, Option<&std::collections::HashSet<u64>>),
) -> Html<String> {
    let (purchased_available, layers_available) = availability;
    let (has_updates, view, confirmed_covers) = selection;
    let (saved, shelf) = saved;
    let filtered = shelf.is_some_and(|shelf| shelf.filter.is_active());
    let mut cards = String::new();
    if items.is_empty() {
        cards.push_str("<div class=\"library-placeholder\"><h2>Вы ещё не сохраняли место чтения</h2><p>Выберите книгу и сохраните позицию в главе, чтобы продолжить позже.</p><a class=\"button button--small\" href=\"/catalog\">Выбрать книгу</a></div>");
    } else {
        for item in items {
            let book = escape_html(&item.book_title);
            let chapter = escape_html(&item.chapter_title);
            let hint = if item.block_index > 0 {
                format!("Фрагмент {}", item.block_index)
            } else {
                "Глава обновлена — проверьте новое содержание".to_owned()
            };
            // Account Home and Library must use the same policy-aware target.
            let target = reading_destination(item);
            let mode = if item.archived_saved {
                "Сохранённая редакция · Удалена"
            } else {
                "Продолжить чтение"
            };
            let art = book_art(item.book_id, !item.archived_saved, confirmed_covers);
            write!(cards, "<article class=\"library-reading-card\">{art}<div class=\"library-reading-card__copy\"><span class=\"library-status\">{mode}</span><h3>{book}</h3><p>Глава {}. {chapter}</p><p class=\"library-card__place\">{hint}</p></div><a class=\"button\" href=\"{target}\">Продолжить</a></article>", item.chapter_no).expect("write HTML");
        }
    }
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
                        shelf_ui::preference_form(book.book_id, *preference, csrf)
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
            shelf_ui::filter_suffix(shelf.filter, shelf.limit)
        });
        write!(
            saved_html,
            "<p class=\"library-cursor\"><a href=\"/me/library?after={after}&amp;view=saved{suffix}\">Другие сохранённые книги</a></p>"
        )
        .expect("writing library cursor");
    }
    let no_content = items.is_empty()
        && saved.items.is_empty()
        && !has_updates
        && purchased_only_html.is_empty();
    let requested = match view {
        Some("saved") => "saved",
        Some("updates") => "updates",
        Some("purchased") => "purchased",
        _ => "reading",
    };
    let selected = requested;
    // V10 groups only the views that have a real actor-scoped projection.
    // More reading states require their own persisted semantics; no demo counts.
    let groups: [(&str, &[(&str, &str)]); 3] = [
        (
            "Библиотека",
            &[("reading", "Читаю"), ("saved", "Сохранено")],
        ),
        ("Отслеживание", &[("updates", "Обновления")]),
        ("Аккаунт", &[("purchased", "Куплено")]),
    ];
    let mut nav = String::new();
    for (group, tabs) in groups {
        write!(
            nav,
            "<div class=\"library-v10__nav-group\"><span class=\"library-v10__nav-label\">{group}</span>"
        )
        .expect("write library group");
        for (key, label) in tabs {
            let current = if *key == selected {
                " aria-current=\"page\""
            } else {
                ""
            };
            write!(
                nav,
                "<a class=\"library-tab\" href=\"/me/library?view={key}\"{current}>{label}</a>"
            )
            .expect("write library nav");
        }
        nav.push_str("</div>");
    }
    let shelf_controls = if selected == "saved" {
        shelf.map_or_else(String::new, shelf_ui::filter_form)
    } else {
        String::new()
    };
    let main = if no_content && selected != "updates" && !filtered {
        "<div class=\"library-onboarding\"><div class=\"library-onboarding__art\" aria-hidden=\"true\"><span></span><span></span><span></span></div><h2>Ваша книжная полка пока пуста</h2><p>Начните с интересной книги. Здесь будут сохранённые истории, новые главы и место, на котором вы остановились.</p><a class=\"button\" href=\"/catalog\">Найти книгу</a></div>".to_owned()
    } else {
        match selected {
            "saved" => format!("<div class=\"library-pane\" id=\"saved-books\"><div class=\"library-pane-head\"><h2>Сохранённые книги</h2></div><div class=\"library-books-grid\">{saved_html}</div></div>"),
            "updates" => updates_html.to_owned(),
            "purchased" => if purchased_only_html.is_empty() {
                "<div class=\"library-placeholder\"><h2>Отдельных книг с покупками пока нет</h2><p>Книги, добавленные вручную, находятся на вкладке «Сохранено». История покупок доступна отдельно.</p></div>".to_owned()
            } else {
                purchased_only_html.to_owned()
            },
            _ => format!("<div class=\"library-pane\" id=\"continue-reading\"><div class=\"library-pane-head\"><h2>Продолжить чтение</h2></div><div class=\"library-reading-list\">{cards}</div></div>"),
        }
    };
    let purchased_link = if purchased_available {
        "<a href=\"/me/purchases\">Мои купленные главы</a>"
    } else {
        ""
    };
    let layers_link = if layers_available {
        "<a href=\"/me/library/layers\">Мои пакеты доступа</a>"
    } else {
        ""
    };
    let html = format!(
        "<section class=\"section library-v2\"><div class=\"container library-shell\">\
         <nav class=\"breadcrumbs\" aria-label=\"Навигационная цепочка\"><a href=\"/me\">Мой кабинет</a><span aria-hidden=\"true\">/</span><span aria-current=\"page\">Библиотека</span></nav>\
         <div class=\"library-topline\"><h1>Моя библиотека</h1><div class=\"library-top-actions\"><a class=\"button button--small\" href=\"/catalog\">Найти книгу</a><a class=\"library-friends-link\" href=\"/library/shared\">Рекомендации друзей</a></div></div>\
         <div class=\"library-v10__layout\">\
         <aside class=\"library-v10__sidebar\">\
         <nav class=\"library-tabs\" aria-label=\"Разделы библиотеки\">{nav}</nav>\
         <div class=\"library-quick-links\">{purchased_link}{layers_link}</div></aside>\
         <div class=\"library-v10__main\"><!--LIBRARY_DISPLAY_CONTROLS-->{shelf_controls}<div class=\"library-v10__results\">{main}</div></div>\
         </div></div></section>"
    );
    layout(
        "Моя библиотека",
        "Продолжить чтение в личной библиотеке.",
        &html,
    )
}

fn update_cards(
    updates: &tor_reading::repositories::follow_updates::FollowedReleasePage,
    checkout_enabled: bool,
    paid_reader_available: bool,
    owned: &[tor_commerce::services::reader_views::ReadablePurchaseLink],
    csrf: &str,
    confirmed_covers: Option<&std::collections::HashSet<u64>>,
) -> String {
    let mut body = String::new();
    if updates.items.is_empty() {
        body.push_str("<div class=\"library-placeholder\"><h2>Новых глав пока нет</h2><p>После подписки на книгу или автора новые публикации появятся здесь.</p></div>");
    } else {
        for item in &updates.items {
            let book = escape_html(&item.book_title);
            let chapter = escape_html(&item.chapter_title);
            let purchased = owned.iter().find(|row| row.chapter_id == item.chapter_id);
            let (state, link, button) = if item.is_paid {
                let price = format!("{} PC", crate::pc_amount::amount(item.price_minor));
                if let Some(purchase) = purchased {
                    if paid_reader_available {
                        (
                            format!("Купленная глава · {price}"),
                            format!(
                                "/read/paid/{}?purchase_id={}",
                                item.chapter_id, purchase.purchase_id
                            ),
                            "Читать купленную главу",
                        )
                    } else {
                        (
                            format!("Купленная глава · {price}"),
                            String::new(),
                            "Чтение временно недоступно",
                        )
                    }
                } else if checkout_enabled {
                    (
                        format!("Платная глава · {price}"),
                        format!("/me/books/{}/buy-chapters", item.book_id),
                        "Перейти к покупке",
                    )
                } else {
                    (
                        format!("Платная глава · {price}"),
                        format!("/reader/{}", item.chapter_id),
                        "Условия доступа",
                    )
                }
            } else {
                // The private followed-books feed is for an authenticated reader:
                // use the progress/completion-capable route, not the public preview.
                (
                    "Бесплатная глава".to_owned(),
                    format!("/read/{}", item.chapter_id),
                    "Читать",
                )
            };
            let action = if link.is_empty() {
                format!("<span class=\"library-card__place\">{button}</span>")
            } else {
                format!("<a class=\"button button--small\" href=\"{link}\">{button}</a>")
            };
            let (read_state, read_label, read_hint) = if item.is_read {
                ("unread", "Отметить непрочитанной", "Просмотрено")
            } else {
                ("read", "Отметить прочитанной", "Новое")
            };
            let read_control = format!(
                "<form method=\"post\" action=\"/me/updates/{}/read-state\">\
                 <input type=\"hidden\" name=\"csrf_token\" value=\"{}\">\
                 <input type=\"hidden\" name=\"state\" value=\"{read_state}\">\
                 <button class=\"button button--small\" type=\"submit\">{read_label}</button>\
                 </form>",
                item.chapter_id,
                escape_html(csrf),
            );
            let art = book_art(item.book_id, true, confirmed_covers);
            write!(
                body,
                "<article class=\"library-update-card\">{art}<div class=\"library-update-card__copy\"><span class=\"library-status\">{state} · {read_hint}</span><h3>{book}</h3><p>Глава {}. {chapter}</p></div><div class=\"library-card__actions\">{action}{read_control}</div></article>",
                item.chapter_number,
            )
            .expect("writing safe HTML");
        }
    }
    let next = updates
        .next_cursor
        .map(|cursor| {
            format!(
                "<p class=\"library-cursor\"><a href=\"/me/library?updates_after={}&amp;view=updates#new-chapters\">Ранее вышедшие главы</a></p>",
                cursor.encode()
            )
        })
        .unwrap_or_default();
    format!(
        "<section class=\"section\" id=\"new-chapters\" aria-labelledby=\"new-chapters-heading\">\
         <h2 id=\"new-chapters-heading\">Новые главы подписок</h2>\
         <p>Здесь показываются бесплатные и платные главы после подписки на книгу или автора.\
         Подписка не даёт доступа к платному тексту.</p>\
         <div class=\"library-update-list\">{body}</div>{next}</section><!--RET_REVISION_CARDS-->"
    )
}

/// Only the reader's E-08 V2 notification ID is acknowledged here. The
/// legacy chapter-first-release receipt must never be mutated by a V2 click.
pub fn library_revision_cards(
    rows: &[tor_social::repositories::notifications::UserNotification],
    csrf: &str,
) -> String {
    let mut cards = String::new();
    for row in rows.iter().filter(|row| row.kind == "chapter_updated") {
        let Some(chapter_id) = row
            .url
            .strip_prefix("/read/")
            .and_then(|value| value.parse::<i64>().ok())
            .filter(|id| *id > 0)
        else {
            continue;
        };
        let status = if row.is_read {
            "Просмотрено"
        } else {
            "Обновилось"
        };
        let label = if row.is_read {
            "Открыть редакцию"
        } else {
            "Открыть и отметить просмотренным"
        };
        write!(
            cards,
            "<article class=\"library-update-card\" data-revision-notice-id=\"{}\">\
             <div class=\"library-update-card__copy\">\
             <span class=\"library-status\">Глава обновлена · {status}</span>\
             <h3>{}</h3><p>{}</p></div>\
             <div class=\"library-card__actions\">\
             <form method=\"post\" action=\"/notifications/{}/read\">\
             <input type=\"hidden\" name=\"csrf_token\" value=\"{}\">\
             <input type=\"hidden\" name=\"next\" value=\"/read/{chapter_id}\">\
             <button class=\"button button--small\" type=\"submit\">{label}</button>\
             </form></div></article>",
            row.id,
            escape_html(&row.title),
            escape_html(&row.body),
            row.id,
            escape_html(csrf),
        )
        .expect("write actor-scoped revision card");
    }
    if cards.is_empty() {
        cards.push_str("<p class=\"library-placeholder\">Обновлённых глав пока нет.</p>");
    }
    format!(
        "<section class=\"section\" id=\"updated-chapters\" aria-label=\"Обновлённые главы\">\
         <h2>Обновились</h2><p>Новые редакции уже опубликованных бесплатных глав.\
         Открытие отмечает только эту редакцию, не новый выпуск и не прочтение текста.</p>\
         <div class=\"library-update-list\">{cards}</div>\
         <p><a href=\"/notifications?tab=revisions\">Все обновлённые главы</a></p></section>"
    )
}

#[cfg(test)]
#[path = "library/workspace/tests.rs"]
mod workspace_tests;

#[cfg(test)]
#[path = "library/update/tests.rs"]
mod update_tests;

#[cfg(test)]
#[path = "library/pending/tests.rs"]
mod pending_library_tests;

#[cfg(test)]
mod archived_continue_tests {
    use super::*;
    use tor_reading::{
        repositories::follow_updates::FollowedReleasePage,
        services::{library::SavedBookPage, progress::ContinueReading},
    };

    #[test]
    fn archived_free_v1_resume_never_links_to_public_reader() {
        let saved = SavedBookPage {
            items: vec![],
            next_cursor: None,
        };
        let updates = FollowedReleasePage {
            items: vec![],
            next_cursor: None,
        };
        let items = [ContinueReading {
            book_id: 44,
            book_title: "Удалённая <книга>".into(),
            chapter_id: 71,
            chapter_no: 2,
            chapter_title: "Сохранённая глава".into(),
            block_index: 3,
            archived_saved: true,
        }];
        let html = my_library_with_updates_and_layers_and_purchased_only_selected(
            &items,
            &saved,
            "csrf",
            (false, false),
            false,
            (&updates, &[]),
            (
                &tor_reading::services::library::PurchasedOnlyBookPage {
                    items: vec![],
                    next_cursor: None,
                },
                Some("reading"),
                None,
            ),
        )
        .0;
        assert!(html.contains("href=\"/me/library/saved/71#saved-resume\""));
        assert!(html.contains("Сохранённая редакция · Удалена"));
        assert!(html.contains("&lt;книга&gt;"));
        assert!(!html.contains("href=\"/read/71"));

        let public = [ContinueReading {
            archived_saved: false,
            ..items[0].clone()
        }];
        let current = my_library_with_updates_and_layers_and_purchased_only_selected(
            &public,
            &saved,
            "csrf",
            (false, false),
            false,
            (&updates, &[]),
            (
                &tor_reading::services::library::PurchasedOnlyBookPage {
                    items: vec![],
                    next_cursor: None,
                },
                Some("reading"),
                None,
            ),
        )
        .0;
        assert!(current.contains("href=\"/read/71#p-3\""));
        assert!(!current.contains("href=\"/me/library/saved/71"));
    }
}

#[cfg(test)]
#[path = "library/purchased/tests.rs"]
mod purchase_only_book_tests;
