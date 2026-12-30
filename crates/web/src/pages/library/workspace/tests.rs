use super::*;
use tor_reading::{
    repositories::follow_updates::FollowedReleasePage,
    services::{
        library::{PurchasedOnlyBookPage, SavedBookPage},
        progress::ContinueReading,
    },
};

fn blank_saved() -> SavedBookPage {
    SavedBookPage {
        items: vec![],
        next_cursor: None,
    }
}
fn blank_updates() -> FollowedReleasePage {
    FollowedReleasePage {
        items: vec![],
        next_cursor: None,
    }
}
fn blank_purchased() -> PurchasedOnlyBookPage {
    PurchasedOnlyBookPage {
        items: vec![],
        next_cursor: None,
    }
}

#[test]
fn empty_library_has_one_onboarding_state_and_csp_safe_navigation() {
    let updates = blank_updates();
    let purchases = blank_purchased();
    let html = my_library_with_updates_and_layers_and_purchased_only_selected(
        &[],
        &blank_saved(),
        "csrf",
        (false, false),
        false,
        (&updates, &[]),
        (&purchases, None, None),
    )
    .0;
    assert_eq!(html.matches("Ваша книжная полка пока пуста").count(), 1);
    assert!(!html.contains("После подписки новые главы появятся здесь"));
    assert!(html.contains("href=\"/me/library?view=saved\""));
    assert!(html.contains("aria-current=\"page\""));
    let trusted = r#"<script src="/assets/appearance.js"></script>"#;
    assert_eq!(html.matches(trusted).count(), 1);
    assert!(!html.replacen(trusted, "", 1).contains("<script"));
}

#[test]
fn explicit_empty_saved_tab_does_not_claim_entire_library_is_empty() {
    let updates = blank_updates();
    let purchases = blank_purchased();
    let html = my_library_with_updates_and_layers_and_purchased_only_selected(
        &[],
        &blank_saved(),
        "csrf",
        (false, false),
        false,
        (&updates, &[]),
        (&purchases, Some("saved"), None),
    )
    .0;
    assert!(html.contains("Пока нет сохранённых книг"));
    assert!(html.contains("id=\"saved-books\""));
    assert!(!html.contains("Ваша книжная полка пока пуста"));
}

#[test]
fn selected_panels_preserve_private_archive_link_and_cover_boundary() {
    let updates = blank_updates();
    let purchases = blank_purchased();
    let items = [ContinueReading {
        book_id: 9,
        book_title: "Архив <hidden>".to_owned(),
        chapter_id: 23,
        chapter_no: 5,
        chapter_title: "Старая редакция".to_owned(),
        block_index: 3,
        archived_saved: true,
    }];
    let html = my_library_with_updates_and_layers_and_purchased_only_selected(
        &items,
        &blank_saved(),
        "csrf",
        (false, false),
        false,
        (&updates, &[]),
        (&purchases, Some("reading"), None),
    )
    .0;
    assert!(html.contains("href=\"/me/library/saved/23#saved-resume\""));
    assert!(html.contains("&lt;hidden&gt;"));
    assert!(!html.contains("src=\"/covers/9/card.webp\""));
    let saved_html = my_library_with_updates_and_layers_and_purchased_only_selected(
        &items,
        &blank_saved(),
        "csrf",
        (false, false),
        false,
        (&updates, &[]),
        (&purchases, Some("saved"), None),
    )
    .0;
    assert!(saved_html.contains("id=\"saved-books\""));
    assert!(!saved_html.contains("href=\"/me/library/saved/23#saved-resume\""));
}

#[test]
fn public_library_cover_requires_confirmed_public_slot() {
    let mut published = std::collections::HashSet::new();
    let fallback = book_art(13, true, Some(&published));
    assert!(!fallback.contains("<img"));
    assert!(fallback.contains("library-book-art__glyph"));
    assert!(!fallback.contains("onerror="));

    published.insert(13);
    let with_cover = book_art(13, true, Some(&published));
    assert!(with_cover.contains("src=\"/covers/13/card.webp\""));
    assert!(with_cover.contains("library-book-art__glyph"));

    let private = book_art(13, false, Some(&published));
    assert!(!private.contains("/covers/13/card.webp"));
    assert!(private.contains("library-book-art__glyph"));
}

#[test]
fn ui13_library_header_shows_actions_without_decorative_copy() {
    let updates = blank_updates();
    let purchases = blank_purchased();
    let html = my_library_with_updates_and_layers_and_purchased_only_selected(
        &[],
        &blank_saved(),
        "csrf",
        (false, false),
        false,
        (&updates, &[]),
        (&purchases, None, None),
    )
    .0;
    assert!(html.contains("<h1>Моя библиотека</h1>"));
    assert!(!html.contains("library-kicker"));
    assert!(!html.contains("library-intro"));
    assert!(!html.contains("Истории, к которым хочется возвращаться"));
    assert_eq!(html.matches("href=\"/library/shared\"").count(), 1);
    assert!(html.contains("href=\"/catalog\""));
    assert!(html.contains("class=\"library-quick-links\"></div>"));
    for tab in ["reading", "saved", "updates", "purchased", "history", "all"] {
        assert!(html.contains(&format!("href=\"/me/library?view={tab}\"")));
    }
    assert!(html.contains("aria-label=\"Разделы библиотеки\""));
    assert!(html.contains("class=\"library-v10__layout\""));
    assert!(html.contains("class=\"library-v10__sidebar\""));
    assert_eq!(html.matches("class=\"library-v10__nav-group\"").count(), 3);
    for group in ["Библиотека", "Отслеживание", "Аккаунт"] {
        assert!(html.contains(&format!("class=\"library-v10__nav-label\">{group}</span>")));
    }
    assert!(html.contains("<!--LIBRARY_DISPLAY_CONTROLS-->"));
    assert!(html.contains("library-account-back\" href=\"/me\""));
    assert!(html.contains("id=\"library-workspace-nav-toggle\""));
    assert!(html.contains("aria-controls=\"library-workspace-nav\""));
    assert!(!html.contains("aria-controls=\"library-workspace-nav\" checked"));
    assert!(html.contains("class=\"library-v10__results\""));
}

#[test]
fn friend_recommendations_use_the_same_private_workspace() {
    let empty = friend_recommendations("", None, (true, true)).0;
    assert!(empty.contains("class=\"container library-shell\""));
    assert!(empty.contains("class=\"library-v10__layout\""));
    assert!(empty.contains("library-v10__sidebar\""));
    assert!(empty.contains("href=\"/library/shared\" aria-current=\"page\""));
    assert!(empty.contains("library-account-back\" href=\"/me\""));
    assert!(empty.contains("href=\"/me/library\">Моя библиотека</a>"));
    assert!(empty.contains("Рекомендаций пока нет"));
    assert!(empty.contains("href=\"/me/purchases\""));
    assert!(empty.contains("href=\"/me/library/layers\""));
    assert!(!empty.contains("<!--LIBRARY_DISPLAY_CONTROLS-->"));
    assert!(!empty.contains("<!--LIBRARY_NAV_COUNT:"));
    let populated =
        friend_recommendations("<article>Совет друга</article>", None, (false, false)).0;
    assert!(populated.contains("<article>Совет друга</article>"));
    assert!(!populated.contains("Рекомендаций пока нет"));
    assert!(!populated.contains("href=\"/me/purchases\""));
    assert!(!populated.contains("href=\"/me/library/layers\""));
}
