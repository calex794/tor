//! Authenticated reader library with explicit new-chapter updates.
use super::{deny, followed_purchase_links, pages, session_token_digest, AuthState, LibraryQuery};
use crate::auth_cookies::private_response;
use axum::{
    extract::{Query, State},
    http::{HeaderMap, StatusCode},
    response::{Redirect, Response},
};
use tor_reading::{
    repositories::follow_updates::FollowedReleasePage,
    services::library::{
        shelf::{ShelfAge, ShelfPage},
        PurchasedOnlyBookPage, SavedBookPage, MAX_LIBRARY_LIMIT,
    },
};
use tor_search::{domain::catalog_age::CatalogAgeAccess, repositories::PgSearch};

pub(super) async fn my_library(
    State(state): State<AuthState>,
    headers: HeaderMap,
    Query(query): Query<LibraryQuery>,
) -> Response {
    let Some(token) = state.cookies.session_token(&headers) else {
        return private_response(Redirect::to("/login?next=/me/library"), &[]);
    };
    let digest = session_token_digest(&token);
    let user_id = match state.accounts.active_session_user(&digest).await {
        Ok(Some(id)) => id,
        Ok(None) => return private_response(Redirect::to("/login?next=/me/library"), &[]),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    // Query-selected panels work with the strict script-src none CSP.
    // Preserve legacy cursors by deriving the panel when view is omitted.
    let view = query.view.as_deref().or_else(|| {
        if query.all_before.is_some() {
            Some("all")
        } else if query.history_before.is_some() {
            Some("history")
        } else if query.updates_after.is_some() {
            Some("updates")
        } else if query.purchased_after.is_some() {
            Some("purchased")
        } else if query.after.is_some() {
            Some("saved")
        } else {
            None
        }
    });
    if view == Some("history") && query.history_before.is_some_and(|id| id <= 0) {
        return deny(StatusCode::BAD_REQUEST);
    }
    if view == Some("all") && query.all_before.is_some_and(|id| id <= 0) {
        return deny(StatusCode::BAD_REQUEST);
    }
    let all_books = if view == Some("all") {
        state
            .bookmarks
            .all_library_books(user_id, &digest, query.all_before)
            .await
            .ok()
    } else {
        None
    };
    let history = if view == Some("history") {
        state
            .bookmarks
            .reading_history(user_id, &digest, query.history_before)
            .await
            .ok()
    } else {
        None
    };
    let shelf_filter = if view == Some("saved") {
        match tor_reading::services::library::shelf::ShelfFilter::parse(
            query.shelf_q.as_deref(),
            query.shelf_state.as_deref(),
            query.shelf_favorite.as_deref(),
        )
        .and_then(|filter| {
            filter.with_options(query.shelf_age.as_deref(), query.shelf_sort.as_deref())
        }) {
            Ok(filter) => filter,
            Err(_) => return deny(StatusCode::BAD_REQUEST),
        }
    } else {
        tor_reading::services::library::shelf::ShelfFilter::default()
    };
    let age_access = if view == Some("saved") {
        let search = PgSearch::new(state.accounts.pool().clone()).with_session_digest(Some(digest));
        match search.catalog_age_access().await {
            Ok(access) => access,
            Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
        }
    } else {
        CatalogAgeAccess::default()
    };
    if matches!(shelf_filter.age(), Some(ShelfAge::Adult)) && !age_access.adult
        || matches!(shelf_filter.age(), Some(ShelfAge::ProAdult)) && !age_access.pro_adult
    {
        return deny(StatusCode::FORBIDDEN);
    }
    let shelf_limit = query.limit.unwrap_or(30);
    if shelf_limit == 0
        || shelf_limit > MAX_LIBRARY_LIMIT
        || query.after.is_some_and(|id| id <= 0)
        || query.purchased_after.is_some_and(|id| id <= 0)
    {
        return deny(StatusCode::BAD_REQUEST);
    }
    let cursor = match query.updates_after.as_deref() {
        Some(raw) => match tor_reading::repositories::UpdatesCursor::parse(raw) {
            Some(cursor) => Some(cursor),
            None => return deny(StatusCode::BAD_REQUEST),
        },
        None => None,
    };
    let reading_view = !matches!(
        view,
        Some("saved" | "purchased" | "updates" | "all" | "history")
    );
    let books = if reading_view {
        match state.progress.continue_reading(user_id).await {
            Ok(books) => books,
            Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
        }
    } else {
        Vec::new()
    };
    let need_empty_probe = reading_view && books.is_empty();
    let shelf = if view == Some("saved") || need_empty_probe {
        match state
            .bookmarks
            .list_shelf(
                user_id,
                Some(&digest),
                shelf_limit,
                query.after,
                &shelf_filter,
            )
            .await
        {
            Ok(shelf) => shelf,
            Err(tor_reading::services::library::LibraryError::Invalid) => {
                return deny(StatusCode::BAD_REQUEST);
            }
            Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
        }
    } else {
        ShelfPage {
            books: SavedBookPage {
                items: Vec::new(),
                next_cursor: None,
            },
            preferences: Default::default(),
        }
    };
    let saved = &shelf.books;
    let need_empty_probe = need_empty_probe && saved.items.is_empty();
    let purchase_books = if view == Some("purchased") || need_empty_probe {
        match state
            .bookmarks
            .purchased_books(user_id, &digest, 30, query.purchased_after)
            .await
        {
            Ok(page) => page,
            Err(tor_reading::services::library::LibraryError::Invalid) => {
                return deny(StatusCode::BAD_REQUEST);
            }
            Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
        }
    } else {
        PurchasedOnlyBookPage {
            items: Vec::new(),
            next_cursor: None,
        }
    };
    let need_empty_probe = need_empty_probe && purchase_books.items.is_empty();
    let updates = if view == Some("updates") || need_empty_probe {
        match state.follow_updates.latest(user_id, cursor).await {
            Ok(updates) => updates,
            Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
        }
    } else {
        FollowedReleasePage {
            items: Vec::new(),
            next_cursor: None,
        }
    };
    let owned = if view == Some("updates") {
        match followed_purchase_links::for_reader(&state, user_id, &updates).await {
            Ok(owned) => owned,
            Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
        }
    } else {
        Vec::new()
    };
    // Only the selected panel needs enriched metadata. Reuse its exact
    // actor-local facts; do not hydrate cards from invisible panels.
    let mut metadata_ids: Vec<i64> = match view {
        Some("saved") => saved
            .items
            .iter()
            .filter(|book| !book.ordinary_deleted && !book.pending_deletion)
            .map(|book| book.book_id)
            .collect(),
        Some("all") => all_books
            .iter()
            .flat_map(|page| page.items.iter())
            .filter(|book| !book.ordinary_deleted && !book.pending_deletion)
            .map(|book| book.book_id)
            .collect(),
        Some("history") => history
            .iter()
            .flat_map(|page| page.items.iter().map(|item| item.book_id))
            .collect(),
        Some("purchased") => purchase_books
            .items
            .iter()
            .filter(|book| !book.ordinary_deleted && !book.pending_deletion)
            .map(|book| book.book_id)
            .collect(),
        Some("updates") => updates
            .items
            .iter()
            .map(|release| release.book_id)
            .collect(),
        _ => books
            .iter()
            .filter(|book| !book.archived_saved)
            .map(|book| book.book_id)
            .collect(),
    };
    metadata_ids.sort_unstable();
    metadata_ids.dedup();
    let search = PgSearch::new(state.accounts.pool().clone()).with_session_digest(Some(digest));
    // The optional totals share the metadata wait instead of a second
    // sequential round-trip. A slow account still gets its selected panel.
    let (metadata, counts) = tokio::join!(
        search.library_card_metadata(&metadata_ids),
        tokio::time::timeout(
            std::time::Duration::from_millis(200),
            state.bookmarks.navigation_counts(user_id, &digest)
        ),
    );
    let metadata = metadata.unwrap_or_default();
    let counts = counts.ok().and_then(Result::ok).flatten();
    let shelf_progress = metadata
        .iter()
        .map(|(&id, row)| {
            (
                id,
                tor_reading::services::library::shelf::ShelfProgress {
                    published: row.published,
                    completed: row.completed,
                },
            )
        })
        .collect();
    // Resolve only covers attached to currently public, approved BASIC books.
    // Missing or unavailable slots render the illustrated fallback, not a broken image.
    let cover_book_ids: Vec<_> = metadata_ids
        .iter()
        .filter_map(|&id| u64::try_from(id).ok())
        .collect();
    let mut confirmed_covers = std::collections::HashSet::new();
    if state.cover_preview_storage.is_some() {
        let slots =
            tor_books::repositories::cover_slots::PgCoverSlots::new(state.accounts.pool().clone());
        for batch in cover_book_ids.chunks(100) {
            let cards = slots.public_card_ids(batch).await;
            match cards {
                Ok(ids) => confirmed_covers.extend(ids),
                Err(_) => {
                    // Optional artwork failure must not prevent reading.
                    confirmed_covers.clear();
                    break;
                }
            }
        }
    }
    let (csrf, mut cookies) = state.cookies.csrf_for_page(&headers);
    let revisions = if view == Some("updates") {
        let repo = tor_social::repositories::notifications::PgNotifications::new(
            state.accounts.pool().clone(),
        );
        let listed = repo.list_section(user_id, None, 30, "revisions").await;
        match listed {
            Ok(rows) => rows,
            Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
        }
    } else {
        Vec::new()
    };
    let availability = (state.paid_reader_available, state.layer_pages_enabled);
    let updates_and_owned = (&updates, owned.as_slice());
    let purchased_and_view = (&purchase_books, view, Some(&confirmed_covers));
    let mut page = if view == Some("saved") {
        pages::library::my_library_with_shelf(
            &books,
            pages::library::ShelfView {
                page: &shelf,
                filter: &shelf_filter,
                limit: shelf_limit,
                age_access,
                progress: &shelf_progress,
            },
            &csrf,
            availability,
            state.paid_checkout_enabled,
            updates_and_owned,
            purchased_and_view,
        )
    } else {
        pages::my_library_with_updates_and_layers_and_purchased_only_selected(
            &books,
            saved,
            &csrf,
            availability,
            state.paid_checkout_enabled,
            updates_and_owned,
            purchased_and_view,
        )
    };
    if view == Some("all") {
        page.0 = page.0.replace(
            "<!--LIBRARY_ALL_BOOKS-->",
            &pages::library::all_books_cards(all_books.as_ref(), &confirmed_covers),
        );
    }
    if view == Some("history") {
        page.0 = page.0.replace(
            "<!--LIBRARY_READING_HISTORY-->",
            &pages::library::history_cards(history.as_ref(), &confirmed_covers),
        );
    }
    // Per-version read receipts are held by E-08 and never overwrite
    // C-16's (user,chapter) first-release acknowledgement.
    page.0 = page.0.replace(
        "<!--RET_REVISION_CARDS-->",
        &pages::library_revision_cards(&revisions, &csrf),
    );
    page.0 = pages::library::attach_card_metadata(page.0, &metadata, &csrf);
    page.0 = pages::library::attach_navigation_counts(page.0, counts.as_ref());
    // Browser preferences are an allowlisted, presentation-only cookie.
    // Keep private account CSP script-src 'none' unchanged.
    apply_private_library_theme(&mut page.0, &headers);
    // UI-04: layout selection is an allowlisted, script-free presentation
    // preference. It cannot change chapter visibility, rights or purchases.
    let requested_layout = query.layout.as_deref().and_then(library_layout_mode);
    let selected_layout = requested_layout
        .or_else(|| library_layout_cookie(&headers))
        .unwrap_or("standard");
    let suffix = if view == Some("saved") {
        let mut suffix = pages::library::library_shelf_filter_suffix(&shelf_filter, shelf_limit);
        if let Some(after) = query.after {
            use std::fmt::Write;
            write!(suffix, "&amp;after={after}").expect("write library cursor");
        }
        suffix
    } else if view == Some("all") {
        query
            .all_before
            .map_or_else(String::new, |id| format!("&amp;all_before={id}"))
    } else if view == Some("history") {
        query
            .history_before
            .map_or_else(String::new, |id| format!("&amp;history_before={id}"))
    } else if view == Some("purchased") {
        query
            .purchased_after
            .map_or_else(String::new, |id| format!("&amp;purchased_after={id}"))
    } else if view == Some("updates") {
        cursor.map_or_else(String::new, |cursor| {
            format!("&amp;updates_after={}", cursor.encode())
        })
    } else {
        String::new()
    };
    apply_library_layout(&mut page.0, selected_layout, view, &suffix);
    if let Some(selected) = requested_layout {
        let secure = if state.cookies.secure { "; Secure" } else { "" };
        cookies.push(format!(
            "tor-ui-library-v1={selected}; Path=/; Max-Age=31536000; HttpOnly; SameSite=Lax{secure}"
        ));
    }
    let mut response = private_response(page, &cookies);
    response
        .extensions_mut()
        .insert(crate::recommendation_http::LibraryOccupied(metadata_ids));
    response
}

/// Render the preferred *public* color theme without executing scripts on a
/// sensitive authenticated page. Cookie bytes never enter HTML: only a static
/// enum label is substituted after exact matching.
pub(super) fn apply_private_library_theme(html: &mut String, headers: &HeaderMap) {
    pages::site_theme::apply_cookie(html, headers);
    // Active ordinary shells already omit the unrelated aggregate centrally.
    // Retain the old direct-render fallback for isolated library callers.
    *html = html.replacen("<script src=\"/assets/appearance.js\"></script>", "", 1);
}

#[cfg(test)]
mod private_library_appearance_tests {
    use super::apply_private_library_theme;
    use axum::http::{header, HeaderMap, HeaderValue};

    fn rendered(cookie: Option<&'static str>) -> String {
        let mut headers = HeaderMap::new();
        if let Some(cookie) = cookie {
            headers.insert(header::COOKIE, HeaderValue::from_static(cookie));
        }
        let mut html = String::from(
            "<html lang=\"ru\"><head><script src=\"/assets/appearance.js\"></script></head>\
             <body><form action=\"/me/library/1/remove\"></form></body></html>",
        );
        apply_private_library_theme(&mut html, &headers);
        assert!(!html.contains("<script"));
        assert!(html.contains("<form action=\"/me/library/1/remove\">"));
        html
    }

    #[test]
    fn private_library_theme_cookie_is_server_rendered_with_strict_whitelist() {
        for mode in ["light", "dark", "system"] {
            let header = format!("x=unused; tor-ui-theme-v1={mode}; y=other");
            let mut headers = HeaderMap::new();
            headers.insert(header::COOKIE, HeaderValue::from_str(&header).unwrap());
            let mut html = String::from("<html lang=\"ru\"><body>Без скрипта</body></html>");
            apply_private_library_theme(&mut html, &headers);
            assert!(html.starts_with(&format!("<html lang=\"ru\" data-tor-theme=\"{mode}\">")));
        }
        assert_eq!(
            rendered(None).matches("data-tor-theme").count(),
            0,
            "no cookie must retain the OS theme and server-rendered content"
        );
        for hostile in [
            "tor-ui-theme-v1=%22%3E%3Cscript%3E",
            "tor-ui-theme-v1=dark%22",
            "tor-ui-theme-v1=autodark",
            "tor-ui-theme-v1=none",
        ] {
            assert!(!rendered(Some(hostile)).contains("data-tor-theme"));
        }
    }

    #[test]
    fn private_library_does_not_execute_appearance_script() {
        let html = rendered(Some("tor-ui-theme-v1=dark"));
        assert!(html.contains("data-tor-theme=\"dark\""));
        assert!(!html.contains("/assets/appearance.js"));
    }
}

/// CSS-only private library layouts. Only these three exact ASCII values may
/// enter an HTML attribute or persistent cookie.
fn library_layout_mode(candidate: &str) -> Option<&'static str> {
    match candidate {
        "standard" => Some("standard"),
        "compact" => Some("compact"),
        "cards" => Some("cards"),
        _ => None,
    }
}

fn library_layout_cookie(headers: &HeaderMap) -> Option<&'static str> {
    for raw in headers.get_all(axum::http::header::COOKIE).iter() {
        let Ok(raw) = raw.to_str() else {
            continue;
        };
        for item in raw.split(';') {
            if let Some(("tor-ui-library-v1", mode)) = item.trim().split_once('=')
                && let Some(mode) = library_layout_mode(mode)
            {
                return Some(mode);
            }
        }
    }
    None
}

/// The real account page keeps the exact same DOM elements, forms, and links.
/// The only mutations are a validated CSS attribute and a native nav.
fn apply_library_layout(html: &mut String, mode: &str, view: Option<&str>, suffix: &str) {
    let selected = library_layout_mode(mode).unwrap_or("standard");
    let active_tab = match view {
        Some("saved") => "saved",
        Some("updates") => "updates",
        Some("purchased") => "purchased",
        Some("history") => "history",
        Some("all") => "all",
        _ => "reading",
    };
    let mut controls = String::from(
        "<nav class=\"library-display-controls\" aria-label=\"Вид личной библиотеки\">\
         <span class=\"library-display-controls__label\">Отображение:</span>",
    );
    for (name, label) in [
        ("standard", "Обычный"),
        ("compact", "Компактный"),
        ("cards", "Карточки"),
    ] {
        let current = if name == selected {
            " aria-current=\"true\""
        } else {
            ""
        };
        use std::fmt::Write;
        write!(
            controls,
            "<a href=\"/me/library?view={active_tab}&amp;layout={name}{suffix}\"{current}>{label}</a>"
        )
        .expect("write static library layout link");
    }
    controls.push_str("</nav>");
    *html = html.replacen(
        "class=\"section library-v2\"",
        &format!("class=\"section library-v2\" data-tor-library-layout=\"{selected}\""),
        1,
    );
    *html = html.replacen("<!--LIBRARY_DISPLAY_CONTROLS-->", &controls, 1);
}

#[cfg(test)]
mod private_library_layout_tests {
    use super::{apply_library_layout, library_layout_cookie, library_layout_mode};
    use axum::http::{header, HeaderMap, HeaderValue};

    #[test]
    fn layout_cookie_accepts_only_three_static_values() {
        for mode in ["standard", "compact", "cards"] {
            let mut headers = HeaderMap::new();
            let cookie = format!("a=x; tor-ui-library-v1={mode}; b=y");
            headers.insert(header::COOKIE, HeaderValue::from_str(&cookie).unwrap());
            assert_eq!(library_layout_cookie(&headers), Some(mode));
            assert_eq!(library_layout_mode(mode), Some(mode));
        }
        for invalid in ["", "unknown", "cards><script", "Cards", "%3Cscript%3E"] {
            assert_eq!(library_layout_mode(invalid), None);
            let mut headers = HeaderMap::new();
            headers.insert(
                header::COOKIE,
                HeaderValue::from_str(&format!("tor-ui-library-v1={invalid}")).unwrap(),
            );
            assert_eq!(library_layout_cookie(&headers), None);
        }
    }

    #[test]
    fn three_css_layouts_preserve_library_links_and_script_free_controls() {
        for mode in ["standard", "compact", "cards"] {
            for tab in ["reading", "saved", "updates", "purchased", "history", "all"] {
                let mut html = String::from(
                    "<html lang=\"ru\"><section class=\"section library-v2\">\
                     <nav class=\"library-tabs\"><a href=\"/me/library?view=saved\">Сохранено</a></nav>\
                     <div class=\"library-v10__main\"><!--LIBRARY_DISPLAY_CONTROLS--></div>\
                     <form method=\"post\" action=\"/me/library/5/remove\">\
                     <button>Убрать</button></form></section></html>",
                );
                apply_library_layout(&mut html, mode, Some(tab), "");
                assert!(html.contains(&format!("data-tor-library-layout=\"{mode}\"")));
                assert_eq!(html.matches("aria-current=\"true\"").count(), 1);
                assert!(html.contains("<div class=\"library-v10__main\"><nav"));
                assert!(!html.contains("<!--LIBRARY_DISPLAY_CONTROLS-->"));
                assert!(html.contains(&format!(
                    "href=\"/me/library?view={tab}&amp;layout={mode}\" aria-current=\"true\""
                )));
                assert!(html.contains("action=\"/me/library/5/remove\""));
                assert!(html.contains("<a href=\"/me/library?view=saved\">"));
                assert!(!html.contains("<script"));
            }
        }
        let mut html = String::from(
            "<html lang=\"ru\"><section class=\"section library-v2\">\
             <nav class=\"library-tabs\"></nav><!--LIBRARY_DISPLAY_CONTROLS--></section></html>",
        );
        apply_library_layout(&mut html, "><script", Some("<img>"), "");
        assert!(html.contains("data-tor-library-layout=\"standard\""));
        assert!(html.contains("?view=reading&amp;layout=standard"));
        assert!(!html.contains("<script"));
    }
}
