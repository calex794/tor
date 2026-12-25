//! Signed-in reading library and book/creator-follow release feed.
use super::{escape_html, private_account_layout as layout};
use axum::response::Html;
use std::fmt::Write;
mod all_books_ui;
mod card_metadata;
mod history_ui;
mod navigation;
pub(crate) use all_books_ui::all_books_cards;
pub(crate) use card_metadata::attach as attach_card_metadata;
use card_metadata::book_art;
pub(crate) use navigation::attach_counts as attach_navigation_counts;
mod shelf_ui;
pub(crate) use history_ui::history_cards;
pub(crate) use shelf_ui::{filter_suffix as library_shelf_filter_suffix, ShelfView};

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
    shelf: ShelfView<'_>,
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
        (&shelf.page.books, Some(shelf)),
        csrf,
        availability,
        checkout_enabled,
        updates_and_owned,
        purchased_and_view,
    )
}

fn render_library(
    items: &[tor_reading::services::progress::ContinueReading],
    saved: (
        &tor_reading::services::library::SavedBookPage,
        Option<ShelfView<'_>>,
    ),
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
        let meta = card_metadata::marker(
            book.book_id,
            !book.ordinary_deleted && !book.pending_deletion,
            false,
        );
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
            "<article class=\"library-shelf-card\">{art}<div class=\"library-shelf-card__body\"><h3>{title}</h3>{status}{meta}{navigation}</div></article>"
        )
        .expect("write purchased-only book");
    }
    let count = page.items.len();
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
         <p class=\"library-v10__page-count\">Показано на странице: {count}</p>\
         <div class=\"library-books-grid\">{cards}</div>{next}</section>"
    )
}

fn my_library_inner(
    items: &[tor_reading::services::progress::ContinueReading],
    saved: (
        &tor_reading::services::library::SavedBookPage,
        Option<ShelfView<'_>>,
    ),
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
            let meta = card_metadata::marker(item.book_id, !item.archived_saved, false);
            write!(cards, "<article class=\"library-reading-card\">{art}<div class=\"library-reading-card__copy\"><span class=\"library-status\">{mode}</span><h3>{book}</h3>{meta}<p>Глава {}. {chapter}</p><p class=\"library-card__place\">{hint}</p></div><a class=\"button\" href=\"{target}\">Продолжить</a></article>", item.chapter_no).expect("write HTML");
        }
    }
    let saved_html = shelf_ui::saved_cards(saved, shelf, csrf, confirmed_covers);
    let no_content = items.is_empty()
        && saved.items.is_empty()
        && !has_updates
        && purchased_only_html.is_empty();
    let requested = match view {
        Some("saved") => "saved",
        Some("updates") => "updates",
        Some("purchased") => "purchased",
        Some("history") => "history",
        Some("all") => "all",
        _ => "reading",
    };
    let selected = requested;
    let nav = navigation::render(selected, shelf.map(|view| view.filter));
    let shelf_controls = if selected == "saved" {
        shelf.map_or_else(String::new, shelf_ui::filter_form)
    } else {
        String::new()
    };
    let main = if selected == "all" {
        "<!--LIBRARY_ALL_BOOKS-->".to_owned()
    } else if selected == "history" {
        "<!--LIBRARY_READING_HISTORY-->".to_owned()
    } else if no_content && selected == "reading" && !filtered {
        empty_state(
            "Ваша книжная полка пока пуста",
            "Начните с интересной книги. Здесь будут сохранённые истории, новые главы и место, на котором вы остановились.",
            "/catalog",
            "Найти книгу",
        )
    } else {
        match selected {
            "saved" => format!("<div class=\"library-pane\" id=\"saved-books\"><div class=\"library-pane-head\"><h2>Сохранённые книги</h2></div><div class=\"library-books-grid\">{saved_html}</div></div>"),
            "updates" => updates_html.to_owned(),
            "purchased" => if purchased_only_html.is_empty() {
                "<div class=\"library-placeholder\"><h2>Книг с покупками пока нет</h2><p>Здесь появятся книги с доступными приобретёнными главами.</p></div>".to_owned()
            } else {
                purchased_only_html.to_owned()
            },
            _ => format!("<div class=\"library-pane\" id=\"continue-reading\"><div class=\"library-pane-head\"><h2>Продолжить чтение</h2></div><div class=\"library-reading-list\">{cards}</div></div>"),
        }
    };
    let toolbar = format!("<!--LIBRARY_DISPLAY_CONTROLS-->{shelf_controls}");
    let html = workspace(
        "Моя библиотека",
        &nav,
        (purchased_available, layers_available),
        &toolbar,
        &main,
        false,
    );
    layout(
        "Моя библиотека",
        "Продолжить чтение в личной библиотеке.",
        &html,
    )
}

// All library tabs use this same SSR workspace. A deep link must have
// a deterministic return to Account Home, without a browser-history script.
fn workspace(
    title: &str,
    nav: &str,
    availability: (bool, bool),
    toolbar: &str,
    main: &str,
    shared: bool,
) -> String {
    let (purchased_available, layers_available) = availability;
    let purchased_link = if purchased_available {
        "<a href=\"/me/purchases\">Мои приобретения</a>"
    } else {
        ""
    };
    let layers_link = if layers_available {
        "<a href=\"/me/library/layers\">Мои пакеты доступа</a>"
    } else {
        ""
    };
    let action = if shared {
        r#"<a class="ui-button ui-button--ghost" href="/me/library">Моя библиотека</a>"#
    } else {
        r#"<a class="button button--small" href="/catalog">Найти книгу</a>"#
    };
    let title = escape_html(title);
    format!(
        r#"<section class="section library-v2"><div class="container library-shell">
        <div class="library-v10__layout">
        <aside class="library-v10__sidebar" aria-label="Меню библиотеки">
        <a class="ui-button ui-button--ghost library-account-back" href="/me"><span aria-hidden="true">←</span> Личный кабинет</a>
        <input class="workspace-nav-toggle__input" type="checkbox" id="library-workspace-nav-toggle" aria-label="Показать разделы библиотеки" aria-controls="library-workspace-nav" checked>
        <label class="workspace-nav-toggle__label" for="library-workspace-nav-toggle"><span class="workspace-nav-toggle__current">{title}</span><span class="workspace-nav-toggle__action">Разделы</span></label>
        <div class="library-v10__nav-body" id="library-workspace-nav">
        <nav class="library-tabs" aria-label="Разделы библиотеки">{nav}</nav>
        <div class="library-quick-links">{purchased_link}{layers_link}</div></div></aside>
        <div class="library-v10__main"><div class="library-topline"><h1>{title}</h1><div class="library-top-actions">{action}</div></div>
        {toolbar}<div class="library-v10__results">{main}</div></div>
        </div></div></section>"#
    )
}

fn empty_state(title: &str, description: &str, href: &str, label: &str) -> String {
    let (title, description, href, label) = (
        escape_html(title),
        escape_html(description),
        escape_html(href),
        escape_html(label),
    );
    format!(
        r#"<div class="library-onboarding"><div class="library-onboarding__art" aria-hidden="true"><span></span><span></span><span></span></div><h2>{title}</h2><p>{description}</p><a class="button" href="{href}">{label}</a></div>"#
    )
}

pub(crate) fn friend_recommendations(
    content: &str,
    counts: Option<&tor_reading::services::library::shelf::LibraryNavigationCounts>,
    availability: (bool, bool),
) -> Html<String> {
    let nav = navigation::attach_counts(navigation::render("shared", None), counts);
    let main = if content.is_empty() {
        empty_state(
            "Рекомендаций пока нет",
            "Здесь появятся книги, которыми с вами поделятся друзья. Рекомендации не открывают доступ к платным главам.",
            "/catalog",
            "Найти книгу",
        )
    } else {
        format!(
            r#"<p class="library-share-note">Рекомендации не открывают доступ к платным главам.</p><div class="library-share-list">{content}</div>"#
        )
    };
    layout(
        "Рекомендации друзей",
        "Рекомендации книг друзей",
        &workspace("Рекомендации друзей", &nav, availability, "", &main, true),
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
            let meta = card_metadata::marker(item.book_id, true, false);
            write!(
                body,
                "<article class=\"library-update-card\">{art}<div class=\"library-update-card__copy\"><span class=\"library-status\">{state} · {read_hint}</span><h3>{book}</h3>{meta}<p>Глава {}. {chapter}</p></div><div class=\"library-card__actions\">{action}{read_control}</div></article>",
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
