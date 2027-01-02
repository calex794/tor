//! H/UI-08: owner list, shared navigation and consistent logout CSRF.
use super::*;

#[path = "h_author_index_cases/workspace_roles.rs"]
mod workspace_roles;

pub(super) fn editor_navigation(html: &str, target: &str, current: &str) {
    assert!(html.contains("account-sidebar"));
    assert!(html.contains(&format!("href=\"{target}\" aria-current=\"{current}\"")));
    let tokens: Vec<_> = html
        .split("name=\"csrf_token\" value=\"")
        .skip(1)
        .map(|tail| tail.split('"').next().unwrap())
        .collect();
    assert!(tokens.len() >= 2, "editor and logout must both carry CSRF");
    assert!(tokens.iter().all(|token| *token == tokens[0]));
}

pub(super) async fn owner_workspace(app: &Router, session: &str, book_path: &str) {
    let canonical = book_path.strip_prefix("/me").expect("owner book path");
    let redirect = send(app, request("GET", book_path, "", session, ORIGIN)).await;
    assert_eq!(redirect.status(), StatusCode::SEE_OTHER);
    assert_eq!(redirect.headers()[header::LOCATION], canonical);
    assert_eq!(redirect.headers()[header::CACHE_CONTROL], "no-store");
    let page = send(app, request("GET", canonical, "", session, ORIGIN)).await;
    assert_eq!(page.status(), StatusCode::OK);
    assert_eq!(page.headers()[header::CACHE_CONTROL], "no-store");
    let csrf_cookie = cookie(&page, "tor-dev-csrf=");
    let token = csrf_cookie.split_once('=').unwrap().1;
    let html = body_of(page).await;
    assert!(html.contains("&lt;script&gt;"));
    assert!(!html.contains("<script>"));
    assert!(html.contains("book-detail-v14"));
    assert!(html.contains("id=\"book-state\""));
    assert!(html.contains("id=\"chapters\""));
    assert!(!html.contains("author-book-workspace"));
    for field in html.split("name=\"csrf_token\" value=\"").skip(1) {
        assert_eq!(field.split('"').next().unwrap(), token);
    }
}

pub(super) async fn owner_index(app: &Router, session: &str, book_path: &str) {
    let guest = send(app, request("GET", "/me/books", "", "", ORIGIN)).await;
    assert_eq!(guest.status(), StatusCode::SEE_OTHER);
    assert_eq!(guest.headers()[header::LOCATION], "/login");
    let page = send(app, request("GET", "/me/books", "", session, ORIGIN)).await;
    assert_eq!(page.status(), StatusCode::OK);
    assert_eq!(page.headers()[header::CACHE_CONTROL], "no-store");
    let csrf_cookie = cookie(&page, "tor-dev-csrf=");
    let expected = csrf_cookie.split_once('=').unwrap().1;
    let html = body_of(page).await;
    let canonical = book_path.strip_prefix("/me").expect("owner book path");
    assert!(html.contains(&format!("href=\"{canonical}\"")));
    assert!(html.contains("account-sidebar"));
    assert!(html.contains("href=\"/me/books\" aria-current=\"page\""));
    assert!(html.contains("&lt;script&gt;"));
    assert!(!html.contains("<script>"));
    for token in html.split("name=\"csrf_token\" value=\"").skip(1) {
        assert_eq!(token.split('"').next().unwrap(), expected);
    }
    let reused = send(
        app,
        request(
            "GET",
            "/me/books",
            "",
            &format!("{session}; {csrf_cookie}"),
            ORIGIN,
        ),
    )
    .await;
    assert_eq!(reused.status(), StatusCode::OK);
    assert!(reused.headers().get(header::SET_COOKIE).is_none());
}

/// The retired publication command is an authorized, non-mutating redirect.
/// The canonical page remains private until site moderation approves the book.
pub(super) async fn publication_result(
    app: &Router,
    session: &str,
    book_path: &str,
    released: Response,
) {
    assert_eq!(released.status(), StatusCode::SEE_OTHER);
    let public_path = book_path.strip_prefix("/me").expect("owner book path");
    let registration_path = format!("{book_path}/registration-status");
    assert_eq!(
        released.headers()[header::LOCATION].to_str().unwrap(),
        format!("{public_path}#book-state")
    );
    let status = send(app, request("GET", public_path, "", session, ORIGIN)).await;
    assert_eq!(status.status(), StatusCode::OK);
    assert_eq!(status.headers()[header::CACHE_CONTROL], "no-store");
    let status_html = body_of(status).await;
    assert!(status_html.contains("Ожидает модерации"));
    assert!(!status_html.contains("Опубликовать книгу"));
    assert_eq!(
        send(app, request("GET", &registration_path, "", "", ORIGIN))
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        send(app, request("GET", public_path, "", "", ORIGIN))
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
}

pub(super) async fn creation_related_selection(
    app: &Router,
    session: &str,
    revoked: &str,
    target: i64,
) {
    let page = send(app, request("GET", "/me/books/new", "", session, ORIGIN)).await;
    assert_eq!(page.status(), StatusCode::OK);
    let csrf_cookie = cookie(&page, "tor-dev-csrf=");
    let html = body_of(page).await;
    assert!(html.contains("name=\"related_book_ids\""));
    assert!(html.contains("id=\"related-title-search\""));
    assert!(html.contains("<option value=\"off\" selected>"));
    assert!(html.contains("name=\"opening_mode\""));
    let csrf = csrf_token(&html);
    let key = html
        .split("name=\"command_key\" value=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap();
    let cookies = format!("{session}; {csrf_cookie}");
    let form = format!("title=ENOT+explicit+related+selection+{target}&target_language=ru&command_key={key}&csrf_token={csrf}");
    let form = format!(
        "{form}&opening_mode=override&opening_enabled=on&opening_count=2&opening_days=4&opening_time=05%3A10&opening_cap=-1"
    );
    let invalid = format!("{form}&related_book_ids={}", i64::MAX);
    assert_eq!(
        send(
            app,
            request("POST", "/me/books", &invalid, &cookies, ORIGIN)
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
    let valid = format!("{form}&related_book_ids={target}&chapter_price_override_pc=1%2C75");
    let ambiguous = format!("{valid}&chapter_price_override_minor=175");
    assert_eq!(
        send(
            app,
            request("POST", "/me/books", &ambiguous, &cookies, ORIGIN)
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
    let invalid = valid.replace("opening_cap=-1", "opening_cap=-2");
    assert_eq!(
        send(
            app,
            request("POST", "/me/books", &invalid, &cookies, ORIGIN)
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST
    );
    let created = send(app, request("POST", "/me/books", &valid, &cookies, ORIGIN)).await;
    assert_eq!(created.status(), StatusCode::SEE_OTHER);
    let location = created.headers()[header::LOCATION]
        .to_str()
        .unwrap()
        .to_owned();
    let legacy = valid.replace(
        "chapter_price_override_pc=1%2C75",
        "chapter_price_override_minor=175",
    );
    let replay = send(app, request("POST", "/me/books", &legacy, &cookies, ORIGIN)).await;
    assert_eq!(replay.status(), StatusCode::SEE_OTHER);
    assert_eq!(replay.headers()[header::LOCATION], location.as_str());
    let changed = valid.replace("opening_cap=-1", "opening_cap=9");
    assert_eq!(
        send(
            app,
            request("POST", "/me/books", &changed, &cookies, ORIGIN)
        )
        .await
        .status(),
        StatusCode::CONFLICT
    );
    let settings = format!("{location}/settings");
    let price_page = send(app, request("GET", &settings, "", session, ORIGIN)).await;
    assert_eq!(price_page.status(), StatusCode::OK);
    let price_html = body_of(price_page).await;
    assert!(price_html.contains("Действующее значение: 1,75 PC"));
    assert!(price_html.contains("<option value=\"override\" selected>"));
    assert!(price_html.contains("value=\"05:10\""));
    assert!(price_html.contains("name=\"configured_cap\" type=\"number\" min=\"-1\" value=\"-1\""));
    let settings = format!("{location}/settings/related");
    let linked = send(app, request("GET", &settings, "", session, ORIGIN)).await;
    assert_eq!(linked.status(), StatusCode::OK);
    assert!(body_of(linked)
        .await
        .contains(&format!("href=\"/books/{target}\"")));
    opening_forms(app, session, revoked, &location).await;
}

async fn opening_forms(app: &Router, session: &str, revoked: &str, location: &str) {
    let account = send(app, request("GET", "/me/settings", "", session, ORIGIN)).await;
    assert_eq!(account.status(), StatusCode::OK);
    let csrf_cookie = cookie(&account, "tor-dev-csrf=");
    let html = body_of(account).await;
    let csrf = csrf_token(&html);
    let cookies = format!("{session}; {csrf_cookie}");
    let form = html.split_once("id=\"author-paid-opening\"").unwrap().1;
    assert!(form.contains("name=\"expected_revision\" value=\"0\""));
    let payload = format!(
        "expected_revision=0&enabled=on&chapters_per_slot=3&interval_days=2&moscow_time=23%3A50&configured_cap=5&csrf_token={csrf}"
    );
    let path = "/me/settings/paid-opening";
    for (body, cookie, origin, status) in [
        (payload.as_str(), session, ORIGIN, StatusCode::FORBIDDEN),
        (
            payload.as_str(),
            cookies.as_str(),
            "https://evil.example",
            StatusCode::FORBIDDEN,
        ),
    ] {
        assert_eq!(
            send(app, request("POST", path, body, cookie, origin))
                .await
                .status(),
            status
        );
    }
    let invalid = payload.replace("23%3A50", "24%3A00");
    assert_eq!(
        send(app, request("POST", path, &invalid, &cookies, ORIGIN))
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        send(app, request("POST", path, &payload, &cookies, ORIGIN))
            .await
            .status(),
        StatusCode::SEE_OTHER
    );
    assert_eq!(
        send(app, request("POST", path, &payload, &cookies, ORIGIN))
            .await
            .status(),
        StatusCode::CONFLICT
    );
    let settings = format!("{location}/settings");
    let path = format!("{settings}/paid-opening");
    let saved = send(app, request("GET", &settings, "", &cookies, ORIGIN)).await;
    assert_eq!(saved.status(), StatusCode::OK);
    let saved = body_of(saved).await;
    assert!(saved.contains("<option value=\"override\" selected>"));
    let select = |revision, mode| {
        format!(
            "expected_ownership=1&expected_revision={revision}&mode={mode}&enabled=on&chapters_per_slot=2&interval_days=4&moscow_time=05%3A10&configured_cap=-1&csrf_token={csrf}"
        )
    };
    let revoked = format!("{revoked}; {csrf_cookie}");
    let inherit = select(1, "inherit");
    assert_eq!(
        send(app, request("POST", &path, &inherit, &revoked, ORIGIN))
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        send(app, request("POST", &path, &inherit, &cookies, ORIGIN))
            .await
            .status(),
        StatusCode::SEE_OTHER
    );
    let saved = send(app, request("GET", &settings, "", &cookies, ORIGIN)).await;
    assert_eq!(saved.headers()[header::CACHE_CONTROL], "no-store");
    let saved = body_of(saved).await;
    assert!(saved.contains("<option value=\"inherit\" selected>"));
    assert!(saved.contains("глав за запуск: 3; интервал: 2 дн.; исходный лимит: 5."));
    assert!(saved.contains("value=\"23:50\""));
    let custom = select(2, "override");
    let (a, b) = tokio::join!(
        send(app, request("POST", &path, &custom, &cookies, ORIGIN)),
        send(app, request("POST", &path, &custom, &cookies, ORIGIN))
    );
    assert!(matches!(
        (a.status(), b.status()),
        (StatusCode::SEE_OTHER, StatusCode::CONFLICT)
            | (StatusCode::CONFLICT, StatusCode::SEE_OTHER)
    ));
    let saved = send(app, request("GET", &settings, "", &cookies, ORIGIN)).await;
    let saved = body_of(saved).await;
    assert!(saved.contains("<option value=\"override\" selected>"));
    assert!(saved.contains("value=\"05:10\""));
    assert!(saved.contains("name=\"configured_cap\" type=\"number\" min=\"-1\" value=\"-1\""));
    let off = select(3, "off");
    assert_eq!(
        send(app, request("POST", &path, &off, &cookies, ORIGIN))
            .await
            .status(),
        StatusCode::SEE_OTHER
    );
    let saved = send(app, request("GET", &settings, "", &cookies, ORIGIN)).await;
    assert!(body_of(saved)
        .await
        .contains("<option value=\"off\" selected>"));
    println!("ENOT_OPENING_NATIVE_SETTINGS_REVISION_AND_INHERITANCE_HTTP_OK");
    println!("ENOT_OPENING_UNIFIED_CREATION_REPLAY_HTTP_OK");
}

pub(super) async fn published_catalog_card(app: &Router, book_id: i64) {
    let gallery = send(
        app,
        request("GET", "/catalog?genre=fantasy", "", "", ORIGIN),
    )
    .await;
    assert_eq!(gallery.status(), StatusCode::OK);
    let html = body_of(gallery).await;
    let href = format!("href=\"/books/{book_id}\"");
    assert!(html.contains(&href));
    assert!(html.contains("book-mini-card__meta"));
    assert!(!html.contains("Alice Voyager"));

    // V5 cards show genres; the original author remains searchable.
    let by_author = send(
        app,
        request(
            "GET",
            "/catalog?q=Alice&genre=fantasy&sort=relevance",
            "",
            "",
            ORIGIN,
        ),
    )
    .await;
    assert_eq!(by_author.status(), StatusCode::OK);
    assert!(body_of(by_author).await.contains(&href));
}

/// A real owner with >100 books: no silent truncation, no cross-owner search.
pub(super) async fn owner_index_pagination(app: &Router, session: &str, book_id: i64) {
    use super::b06_cases::fixture_sql;
    use std::collections::HashSet;
    use tor_books::repositories::postgres::PgAuthoring;
    let catalog = PgCatalog::connect(&std::env::var("TEST_DATABASE_URL").unwrap())
        .await
        .unwrap();
    let repo = PgAuthoring::new(catalog.pool().clone());
    let owner: i64 = fixture_sql(&format!(
        "SELECT owner_user_id FROM books WHERE id={book_id}"
    ))
    .parse()
    .unwrap();
    let mut ids: Vec<i64> = fixture_sql(&format!(
        "INSERT INTO books
          (source_identity,target_language,title,visibility,visibility_status,
           registration_requires_review,owner_user_id,access_level)
         SELECT 'ci:owner-list:{book_id}:' || n,'ru',
                'Owner list fixture {book_id}:' || n,
                'draft','pending_moderation',true,{owner},'basic'
         FROM generate_series(1,105) n RETURNING id"
    ))
    .lines()
    .map(|line| line.parse().unwrap())
    .collect();
    ids.sort_unstable();
    assert_eq!(ids.len(), 105);
    let owned_total = repo.count_owned_books(owner).await.unwrap();
    assert!(owned_total >= 105);
    assert_eq!(repo.count_owned_books(i64::MAX).await.unwrap(), 0);
    let layer_service = tor_commerce::services::layers::LayerService::new(
        tor_commerce::repositories::layers::PgLayers::new(catalog.pool().clone()),
    );
    let actor = tor_contracts::paid_delivery::PositiveId::new(owner).unwrap();
    let absent = tor_contracts::paid_delivery::PositiveId::new(i64::MAX).unwrap();
    assert!(layer_service.can_manage_layers(actor).await.unwrap());
    assert!(!layer_service.can_manage_layers(absent).await.unwrap());
    let oldest = ids[0];
    let mut before = None;
    let mut seen = HashSet::new();
    loop {
        let page = repo
            .list_owned_books_page(owner, None, Some("moderation"), before)
            .await
            .unwrap();
        assert!(page.books.len() <= 30);
        for b in &page.books {
            assert_eq!(b.state, "moderation");
            assert!(seen.insert(b.id), "duplicate keyset row");
            if ids.contains(&b.id) {
                assert_eq!((b.chapter_count, b.paid_count), (0, 0));
                assert!(b.last_release_date.is_none());
            }
        }
        let Some(next) = page.next else { break };
        assert!(before.is_none_or(|previous| next < previous));
        before = Some(next);
    }
    assert!(ids.iter().all(|id| seen.contains(id)));
    let path = format!("/me/books?q={oldest}&status=moderation");
    let found = send(app, request("GET", &path, "", session, ORIGIN)).await;
    assert_eq!(found.status(), StatusCode::OK);
    let html = body_of(found).await;
    assert!(html.contains(&format!(
        r#"class="author-book-link" href="/books/{oldest}""#
    )));
    assert!(!html.contains(&format!(
        r#"class="author-book-link" href="/me/books/{oldest}""#
    )));
    assert!(html.contains(&format!("/books/{oldest}#book-state")));
    assert!(html.contains("На модерации"));
    assert!(!html.contains("Черновик"));
    assert_eq!(html.matches(r#"class="author-workspace__book""#).count(), 1);
    let workspace_total = repo
        .count_workspace_books(
            owner,
            tor_books::services::owned_book_list::WorkspaceRoleFilter::All,
        )
        .await
        .unwrap();
    assert!(workspace_total >= owned_total);
    assert!(html.contains(&format!("Всего книг: {workspace_total}")));
    assert!(html.contains("Найдено: 1"));
    assert!(!html.contains("my-layers-heading"));
    let other: i64 = fixture_sql(&format!(
        "SELECT b.id FROM books b
         WHERE b.owner_user_id IS DISTINCT FROM {owner} AND NOT b.is_deleted
           AND NOT EXISTS (SELECT 1 FROM book_members m WHERE m.book_id=b.id
                           AND m.user_id={owner} AND m.is_active)
         ORDER BY b.id LIMIT 1"
    ))
    .parse()
    .unwrap();
    let foreign = format!("/me/books?q={other}");
    let html = body_of(send(app, request("GET", &foreign, "", session, ORIGIN)).await).await;
    assert!(!html.contains(&format!(
        r#"class="author-book-link" href="/me/books/{other}""#
    )));
    assert!(!html.contains(&format!(
        r#"class="author-book-link" href="/books/{other}""#
    )));
    assert!(html.contains("Нет подходящих книг"));
    for path in ["/me/books?before=0", "/me/books?status=draft"] {
        assert_eq!(
            send(app, request("GET", path, "", session, ORIGIN))
                .await
                .status(),
            StatusCode::BAD_REQUEST
        );
    }
    let first = body_of(
        send(
            app,
            request("GET", "/me/books?status=moderation", "", session, ORIGIN),
        )
        .await,
    )
    .await;
    assert_eq!(
        first.matches(r#"class="author-workspace__book""#).count(),
        25
    );
    assert!(first.contains(r#"name="snapshot""#));
    assert!(first.contains(r#"name="page" value="2""#));
    frozen_owner_list(app, session, &repo, owner, book_id, &ids).await;
    frozen_metric_order(app, session, owner, book_id, &ids).await;
    bulk_schedule_toggle(app, session, &repo, owner, book_id).await;
    workspace_roles::mixed_workspace(app, session, owner, book_id).await;
    println!("H_OWNER_BOOK_INDEX_105_KEYSET_SEARCH_SCOPE_OK");
}

async fn frozen_owner_list(
    app: &Router,
    session: &str,
    repo: &tor_books::repositories::postgres::PgAuthoring,
    owner: i64,
    book_id: i64,
    fixture_ids: &[i64],
) {
    use super::b06_cases::fixture_sql;
    use tor_books::services::owned_book_list::OwnedBookListSpec;

    fn displayed_ids(html: &str) -> Vec<i64> {
        html.split("class=\"author-book-link\" href=\"/books/")
            .skip(1)
            .filter_map(|tail| tail.split('"').next()?.parse().ok())
            .collect()
    }

    let search = format!("Owner list fixture {book_id}:");
    let spec = OwnedBookListSpec::new(
        Some(&search),
        Some("moderation"),
        Some("title"),
        Some("asc"),
        Some(25),
    )
    .unwrap();
    let expected = repo.list_owned_book_order(owner, &spec).await.unwrap();
    assert_eq!(expected.len(), fixture_ids.len());
    let path = format!(
        "/me/books?q=Owner+list+fixture+{book_id}%3A&status=moderation&sort=title&direction=asc&page_size=25"
    );
    let response = send(app, request("GET", &path, "", session, ORIGIN)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let first = body_of(response).await;
    assert_eq!(displayed_ids(&first), expected[..25]);
    let token = first
        .split("name=\"snapshot\" value=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap()
        .to_owned();
    assert_eq!(token.len(), 43);
    let moved = expected[25];
    fixture_sql(&format!(
        "UPDATE books SET title='ZZZ moved fixture {book_id}' WHERE id={moved}"
    ));
    let inserted: i64 = fixture_sql(&format!(
        "INSERT INTO books
          (source_identity,target_language,title,visibility,visibility_status,
           registration_requires_review,owner_user_id,access_level)
         VALUES ('ci:owner-list:{book_id}:new','ru','Owner list fixture {book_id}:000',
                 'draft','pending_moderation',true,{owner},'basic') RETURNING id"
    ))
    .parse()
    .unwrap();
    let second_path = format!("/me/books?snapshot={token}&page=2");
    let second = send(app, request("GET", &second_path, "", session, ORIGIN)).await;
    assert_eq!(second.status(), StatusCode::OK);
    let second = body_of(second).await;
    assert_eq!(displayed_ids(&second), expected[25..50]);
    assert!(second.contains(&format!("ZZZ moved fixture {book_id}")));
    assert!(!displayed_ids(&second).contains(&inserted));
    let returned = send(app, request("GET", "/me/books", "", session, ORIGIN)).await;
    assert_eq!(returned.status(), StatusCode::OK);
    let returned = body_of(returned).await;
    assert_eq!(displayed_ids(&returned), expected[25..50]);
    assert!(returned.contains(&format!(r#"data-snapshot="{token}" data-page="2""#)));
    let back = format!("/me/books?snapshot={token}&page=1");
    assert_eq!(
        displayed_ids(&body_of(send(app, request("GET", &back, "", session, ORIGIN)).await).await),
        expected[..25]
    );
    let refresh = send(
        app,
        request("GET", &format!("{path}&refresh=1"), "", session, ORIGIN),
    )
    .await;
    assert_eq!(refresh.status(), StatusCode::SEE_OTHER);
    let new_path = refresh.headers()[header::LOCATION].to_str().unwrap();
    assert!(!new_path.contains(&token));
    let refreshed = send(app, request("GET", new_path, "", session, ORIGIN)).await;
    assert_eq!(refreshed.status(), StatusCode::OK);
    let refreshed = body_of(refreshed).await;
    assert_eq!(displayed_ids(&refreshed).first(), Some(&inserted));
    assert!(repo
        .hydrate_owned_book_order(i64::MAX, &expected, 0, 25)
        .await
        .unwrap()
        .is_none());
    // Access revoked on a different page still invalidates the whole order.
    let last = *expected.last().unwrap();
    fixture_sql(&format!("UPDATE books SET admin_hold=true WHERE id={last}"));
    let invalidated = send(app, request("GET", &back, "", session, ORIGIN)).await;
    assert_eq!(invalidated.status(), StatusCode::CONFLICT);
    let invalidated = body_of(invalidated).await;
    assert!(displayed_ids(&invalidated).is_empty());
    assert!(!invalidated.contains("Найдено:"));
    fixture_sql(&format!(
        "UPDATE books SET admin_hold=false WHERE id={last}"
    ));
    // Change metadata on two current, owner-scoped rows. The already-issued
    // order is stable, while an explicit new query intersects all filters.
    let candidate = expected[0];
    fixture_sql(&format!(
        "UPDATE books SET project_status='paused',catalog_section='novels/chinese' WHERE id={candidate}"
    ));
    let filter_path = format!(
        "/me/books?q={candidate}&status=moderation&translation=paused&category=novels%2Fchinese&schedule=disabled&refresh=1"
    );
    let response = send(app, request("GET", &filter_path, "", session, ORIGIN)).await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    let filtered_path = response.headers()[header::LOCATION].to_str().unwrap();
    let filtered =
        body_of(send(app, request("GET", filtered_path, "", session, ORIGIN)).await).await;
    assert_eq!(displayed_ids(&filtered), vec![candidate]);
    assert!(filtered.contains("Сбросить фильтры"));
    assert!(filtered.contains("value=\"paused\" selected"));
    assert!(filtered.contains("value=\"novels/chinese\" selected"));
    let no_match = filter_path.replace("schedule=disabled", "schedule=enabled");
    let response = send(app, request("GET", &no_match, "", session, ORIGIN)).await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    let filtered_path = response.headers()[header::LOCATION].to_str().unwrap();
    let filtered =
        body_of(send(app, request("GET", filtered_path, "", session, ORIGIN)).await).await;
    assert!(displayed_ids(&filtered).is_empty());
    assert!(filtered.contains("Нет подходящих книг"));
    for invalid in [
        "/me/books?translation=planned",
        "/me/books?category=bad",
        "/me/books?schedule=bad",
        "/me/books?before=1&translation=paused",
    ] {
        assert_eq!(
            send(app, request("GET", invalid, "", session, ORIGIN))
                .await
                .status(),
            StatusCode::BAD_REQUEST
        );
    }
    println!("H_OWNER_BOOK_FROZEN_ORDER_LIVE_SCOPE_OK");
}

async fn frozen_metric_order(
    app: &Router,
    session: &str,
    owner: i64,
    book_id: i64,
    fixture_ids: &[i64],
) {
    use super::b06_cases::fixture_sql;
    let prefix = format!("ci:owner-list:{book_id}:");
    // All directly inserted fixture books have the same live owner role.
    fixture_sql(&format!(
        "INSERT INTO book_members(book_id,user_id,role,is_active)
         SELECT id,{owner},'owner',true FROM books
         WHERE owner_user_id={owner} AND source_identity LIKE '{prefix}%'
         ON CONFLICT DO NOTHING"
    ));
    let high = fixture_ids[0];
    let rising = fixture_ids[1];
    // Populate daily counter fixtures, not a synthetic sort key in the UI.
    let chapter = |id| {
        fixture_sql(&format!(
            "INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount)
             VALUES({id},1,'Metric fixture','draft','free',0) RETURNING id"
        ))
        .parse::<i64>()
        .unwrap()
    };
    let high_chapter = chapter(high);
    let rising_chapter = chapter(rising);
    fixture_sql(&format!(
        "INSERT INTO book_chapter_open_daily(day,chapter_id,book_id,opens,anonymous_opens)
         VALUES((now() AT TIME ZONE 'UTC')::date,{high_chapter},{high},10,10),
               ((now() AT TIME ZONE 'UTC')::date,{rising_chapter},{rising},1,1)"
    ));
    fn ids(html: &str) -> Vec<i64> {
        html.split("class=\"author-book-link\" href=\"/books/")
            .skip(1)
            .filter_map(|s| s.split('"').next()?.parse().ok())
            .collect()
    }
    let path = format!("/me/books?q=Owner+list+fixture+{book_id}%3A&sort=views&direction=desc");
    let response = send(app, request("GET", &path, "", session, ORIGIN)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let html = body_of(response).await;
    let first = ids(&html);
    assert_eq!(first.len(), 25);
    assert_eq!(first[0], high);
    assert_eq!(first[1], rising);
    let token = html
        .split("name=\"snapshot\" value=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap();
    fixture_sql(&format!(
        "UPDATE book_chapter_open_daily SET opens=100,anonymous_opens=100
         WHERE chapter_id={rising_chapter}"
    ));
    let old = format!("/me/books?snapshot={token}&page=1");
    assert_eq!(
        ids(&body_of(send(app, request("GET", &old, "", session, ORIGIN)).await).await),
        first
    );
    let refresh = send(
        app,
        request("GET", &format!("{path}&refresh=1"), "", session, ORIGIN),
    )
    .await;
    assert_eq!(refresh.status(), StatusCode::SEE_OTHER);
    let new_path = refresh.headers()[header::LOCATION].to_str().unwrap();
    let response = send(app, request("GET", new_path, "", session, ORIGIN)).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(ids(&body_of(response).await)[0], rising);

    // Every selected fixture is pending moderation, so no comparable queue
    // reserve exists; both thresholds must exclude it even if no chapters exist.
    for reserve in ["lt3", "lt7"] {
        let path = format!("/me/books?q={high}&reserve={reserve}&sort=reserve");
        let response = send(app, request("GET", &path, "", session, ORIGIN)).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert!(ids(&body_of(response).await).is_empty());
    }
    for sort in ["income", "reserve"] {
        let path = format!("/me/books?q={high}&sort={sort}");
        let response = send(app, request("GET", &path, "", session, ORIGIN)).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(ids(&body_of(response).await), vec![high]);
    }
    let bad = send(
        app,
        request("GET", "/me/books?reserve=bad", "", session, ORIGIN),
    )
    .await;
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
    println!("H_OWNER_METRIC_ORDER_FROZEN_REFRESH_OK");
}

async fn bulk_schedule_toggle(
    app: &Router,
    session: &str,
    repo: &tor_books::repositories::postgres::PgAuthoring,
    owner: i64,
    book: i64,
) {
    use super::b06_cases::fixture_sql;
    let times = vec!["04:30".to_owned(), "12:00".to_owned()];
    let initial = repo
        .replace_book_delayed_schedule(owner, book, false, 3, &times)
        .await
        .unwrap();
    let refresh = send(
        app,
        request(
            "GET",
            &format!("/me/books?q={book}&refresh=1"),
            "",
            session,
            ORIGIN,
        ),
    )
    .await;
    assert_eq!(refresh.status(), StatusCode::SEE_OTHER);
    let path = refresh.headers()[header::LOCATION].to_str().unwrap();
    let page = send(app, request("GET", path, "", session, ORIGIN)).await;
    assert_eq!(page.status(), StatusCode::OK);
    assert!(page.headers()["content-security-policy"]
        .to_str()
        .unwrap()
        .contains("script-src 'self'"));
    let csrf_cookie = cookie(&page, "tor-dev-csrf=");
    let html = body_of(page).await;
    let csrf = csrf_token(&html);
    let cookies = format!("{session}; {csrf_cookie}");
    let snapshot = html
        .split("name=\"snapshot\" value=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap();
    let target = "/me/books/bulk-schedule";
    let form = |enabled| {
        format!(
        "action=preview&snapshot={snapshot}&mode=explicit&ids={book}&enabled={enabled}&csrf_token={csrf}"
    )
    };
    for (invalid, origin, status) in [
        (form(1), "https://evil.example", StatusCode::FORBIDDEN),
        (
            form(1).replace(csrf, "invalid"),
            ORIGIN,
            StatusCode::FORBIDDEN,
        ),
        (
            form(1).replace(&format!("ids={book}"), "ids=9223372036854775807"),
            ORIGIN,
            StatusCode::BAD_REQUEST,
        ),
    ] {
        let response = send(app, request("POST", target, &invalid, &cookies, origin)).await;
        assert_eq!(response.status(), status);
    }
    let preview = send(app, request("POST", target, &form(1), &cookies, ORIGIN)).await;
    assert_eq!(preview.status(), StatusCode::OK);
    let preview = body_of(preview).await;
    assert!(preview.contains("Будет изменено: 1"));
    assert_eq!(
        repo.get_book_delayed_schedule(owner, book).await.unwrap(),
        initial
    );
    fn plan(html: &str) -> &str {
        html.split("name=\"plan\" value=\"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap()
    }
    let apply = format!("action=apply&plan={}&csrf_token={csrf}", plan(&preview));
    let response = send(app, request("POST", target, &apply, &cookies, ORIGIN)).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(body_of(response)
        .await
        .contains("Успешно: 1. Пропущено: 0. Ошибок: 0."));
    let enabled = repo.get_book_delayed_schedule(owner, book).await.unwrap();
    assert!(enabled.enabled);
    assert_eq!(enabled.interval_days, 3);
    assert_eq!(enabled.publication_times, times);
    assert_eq!(enabled.schedule_revision, initial.schedule_revision + 1);
    let replay = send(app, request("POST", target, &apply, &cookies, ORIGIN)).await;
    assert_eq!(replay.status(), StatusCode::CONFLICT);
    assert_eq!(
        repo.get_book_delayed_schedule(owner, book).await.unwrap(),
        enabled
    );

    let preview =
        body_of(send(app, request("POST", target, &form(0), &cookies, ORIGIN)).await).await;
    let stale = format!("action=apply&plan={}&csrf_token={csrf}", plan(&preview));
    let changed = repo
        .replace_book_delayed_schedule_checked(
            owner,
            book,
            true,
            4,
            &times,
            enabled.schedule_revision,
        )
        .await
        .unwrap();
    let response = send(app, request("POST", target, &stale, &cookies, ORIGIN)).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(body_of(response)
        .await
        .contains("Успешно: 0. Пропущено: 1. Ошибок: 0."));
    assert_eq!(
        repo.get_book_delayed_schedule(owner, book).await.unwrap(),
        changed
    );

    let preview =
        body_of(send(app, request("POST", target, &form(0), &cookies, ORIGIN)).await).await;
    let revoked = format!("action=apply&plan={}&csrf_token={csrf}", plan(&preview));
    fixture_sql(&format!("UPDATE books SET admin_hold=true WHERE id={book}"));
    let response = send(app, request("POST", target, &revoked, &cookies, ORIGIN)).await;
    fixture_sql(&format!(
        "UPDATE books SET admin_hold=false WHERE id={book}"
    ));
    assert_eq!(response.status(), StatusCode::OK);
    assert!(body_of(response)
        .await
        .contains("Успешно: 0. Пропущено: 1. Ошибок: 0."));
    assert_eq!(
        repo.get_book_delayed_schedule(owner, book).await.unwrap(),
        changed
    );

    let preview =
        body_of(send(app, request("POST", target, &form(0), &cookies, ORIGIN)).await).await;
    let apply = format!("action=apply&plan={}&csrf_token={csrf}", plan(&preview));
    let response = send(app, request("POST", target, &apply, &cookies, ORIGIN)).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert!(body_of(response)
        .await
        .contains("Успешно: 1. Пропущено: 0. Ошибок: 0."));
    let final_schedule = repo.get_book_delayed_schedule(owner, book).await.unwrap();
    assert!(!final_schedule.enabled);
    assert_eq!(final_schedule.interval_days, 4);
    assert_eq!(final_schedule.publication_times, times);
    let cadence = format!(
        "action=preview&snapshot={snapshot}&mode=explicit&ids={book}&enabled=cadence&interval_days=5&publication_times=08%3A30%2C08%3A30&csrf_token={csrf}"
    );
    let invalid = cadence.replace("08%3A30%2C08%3A30", "12%3A00%2C08%3A30");
    assert_eq!(
        send(app, request("POST", target, &invalid, &cookies, ORIGIN))
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    let preview =
        body_of(send(app, request("POST", target, &cadence, &cookies, ORIGIN)).await).await;
    assert!(preview.contains("Будет изменено: 1"));
    assert!(preview.contains("08:30, 08:30"));
    assert_eq!(
        repo.get_book_delayed_schedule(owner, book).await.unwrap(),
        final_schedule
    );
    let apply = format!("action=apply&plan={}&csrf_token={csrf}", plan(&preview));
    let response = send(app, request("POST", target, &apply, &cookies, ORIGIN)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let revised = repo.get_book_delayed_schedule(owner, book).await.unwrap();
    assert!(!revised.enabled);
    assert_eq!(revised.interval_days, 5);
    assert_eq!(revised.publication_times, vec!["08:30", "08:30"]);
    assert_eq!(
        revised.schedule_revision,
        final_schedule.schedule_revision + 1
    );
    let unchanged =
        body_of(send(app, request("POST", target, &cadence, &cookies, ORIGIN)).await).await;
    assert!(unchanged.contains("Будет изменено: 0"));
    assert!(!unchanged.contains("name=\"plan\""));
    println!("H_OWNER_SCHEDULE_BULK_PREVIEW_REPLAY_STALE_ACL_OK");
}

pub(super) async fn approved_book_view(app: &Router, book_id: i64, session: &str) {
    let path = format!("/books/{book_id}");
    let page = send(app, request("GET", &path, "", session, ORIGIN)).await;
    assert_eq!(page.status(), StatusCode::OK);
    let html = body_of(page).await;
    assert!(!html.contains("Опубликовать книгу"));
    assert!(html.contains("book-owner-actions"));
    assert!(html.contains("owner-toc-selection"));
}

pub(super) async fn pending_book_view(app: &Router, book_id: i64, session: &str) -> String {
    let path = format!("/books/{book_id}");
    let page = send(app, request("GET", &path, "", session, ORIGIN)).await;
    assert_eq!(page.status(), StatusCode::OK);
    let html = body_of(page).await;
    assert!(!html.contains("Опубликовать книгу"));
    assert!(html.contains("Глава"));
    html
}
