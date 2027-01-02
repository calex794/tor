//! C-08/S007: pending deletion does not erase a reader's private bookshelf.
//! This is NOT a saved free-chapter archive or a completed ordinary deletion.
#![forbid(unsafe_code)]
use axum::{
    body::{to_bytes, Body},
    http::{header, Request, StatusCode},
    response::Response,
    Router,
};
use std::{
    num::NonZeroU32,
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};
use tor_accounts::{
    repositories::PgAccounts,
    services::security::{generate_session_token, hash_password, session_token_digest},
};
use tor_books::repositories::PgCatalog;
use tor_reading::repositories::{PgLibrary, PgReader};
use tower::ServiceExt;

#[path = "c08_pending_library_http_pg/complete.rs"]
mod complete;

const ORIGIN: &str = "http://127.0.0.1:3098";

fn pg(url: &str, sql: &str) -> String {
    assert!(url.ends_with("/tor_ci"), "production database forbidden");
    let output = Command::new("psql")
        .args([
            "-X",
            "-A",
            "-t",
            "-q",
            "-v",
            "ON_ERROR_STOP=1",
            "--dbname",
            url,
            "--command",
            sql,
        ])
        .output()
        .expect("psql");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

async fn call(app: &Router, method: &str, path: &str, cookies: &str, body: &str) -> Response {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::ORIGIN, ORIGIN)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(header::COOKIE, cookies)
        .body(Body::from(body.to_owned()))
        .unwrap();
    app.clone().oneshot(request).await.unwrap()
}

async fn body(response: Response) -> String {
    String::from_utf8(
        to_bytes(response.into_body(), 128 * 1024)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap()
}

// The global REC middleware appends a separately labelled public catalog
// shelf immediately before </main>. A public title may occur there without
// belonging to this actor's saved books. Never exempt private actions or
// titles anywhere else; restricted/pending/held cases still check all HTML.
fn assert_public_fixture_absent_from_shelf(html: &str, book: i64) {
    let (before, after) = match html.split_once("<section class=\"section\" data-rec-panel ") {
        Some((before, panel)) => {
            let (_, after) = panel.split_once("</section>").expect("complete REC panel");
            (before, after)
        }
        None => (html, ""),
    };
    let public_link = format!("href=\"/books/{book}\"");
    for part in [before, after] {
        assert!(!part.contains("Архив &lt;script&gt;"));
        assert!(!part.contains(&public_link));
    }
    for action in ["preferences", "remove"] {
        let private_action = format!("action=\"/me/library/{book}/{action}\"");
        assert!(!html.contains(&private_action));
    }
    assert!(!html.contains(&format!("href=\"/me/library/{book}/saved\"")));
    assert!(!html.contains("Архив <script>"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires disposable PostgreSQL tor_ci"]
async fn c_08_pending_deletion_bookmark_survives_in_private_http_and_json() {
    let url = std::env::var("TEST_DATABASE_URL").expect("disposable PostgreSQL");
    assert!(url.ends_with("/tor_ci"), "no persistent database");
    let catalog = PgCatalog::connect(&url).await.unwrap();
    let pool = catalog.pool().clone();
    let accounts = PgAccounts::from_pool(pool.clone());
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let token = generate_session_token();
    let stranger_token = generate_session_token();
    let csrf = generate_session_token();
    let password = hash_password("C08PendingLibrary2026").unwrap();
    let reader = accounts
        .register_with_session(
            &format!("c08-pending-{nonce}@example.invalid"),
            "Saved reader",
            &password,
            &session_token_digest(&token),
            NonZeroU32::new(3600).unwrap(),
        )
        .await
        .unwrap();
    let other = accounts
        .register_with_session(
            &format!("c08-other-{nonce}@example.invalid"),
            "Other reader",
            &password,
            &session_token_digest(&stranger_token),
            NonZeroU32::new(3600).unwrap(),
        )
        .await
        .unwrap();
    let book: i64 = pg(
        &url,
        &format!(
            "INSERT INTO books(source_identity,target_language,title,visibility,access_level)
             VALUES('ci:c08:pending:{nonce}','ru','Архив <script>', 'public','basic')
             RETURNING id"
        ),
    )
    .parse()
    .unwrap();
    let bookmarks = PgLibrary::new(pool.clone());
    bookmarks.add_book(reader, book).await.unwrap();
    let app = tor_web::router_with_postgres_reading_auth(
        catalog,
        PgReader::new(pool.clone()),
        accounts,
        false,
        ORIGIN.to_owned(),
    );
    let cookie = format!("tor-dev-session={token}; tor-dev-csrf={csrf}");
    let other_cookie = format!("tor-dev-session={stranger_token}; tor-dev-csrf={csrf}");

    let first = call(&app, "GET", "/me/library?view=saved", &cookie, "").await;
    assert_eq!(first.status(), StatusCode::OK);
    assert_eq!(first.headers()[header::CACHE_CONTROL], "no-store");
    let html = body(first).await;
    assert!(!html.contains("Ожидает удаления"));
    assert!(html.contains("Показано на странице: 1"));
    let counts = bookmarks
        .navigation_counts(reader, &session_token_digest(&token))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(counts.saved, 1);
    assert_eq!(counts.all_books, 1);
    assert_eq!(counts.history, 0);
    assert_eq!(counts.favorite, 0);
    assert!(
        html.contains(r#"data-library-count="saved" aria-hidden="true" title="Всего">1</span>"#)
    );
    assert!(html.contains(r#"name="shelf_sort""#));
    assert!(html.contains(r#"name="shelf_age""#));
    assert!(html.contains(&format!("data-library-card-meta=\"{book}\"")));
    assert!(html.contains("Глав: 0"));
    assert!(html.contains(&format!("action=\"/me/books/{book}/follow\"")));
    let follow = format!("/me/books/{book}/follow");
    let unfollow = format!("/me/books/{book}/unfollow");
    let payload = format!("csrf_token={csrf}&return_to_library=1");
    assert_eq!(
        call(&app, "POST", &follow, &cookie, "return_to_library=1")
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    let response = call(&app, "POST", &follow, &cookie, &payload).await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        response.headers()[header::LOCATION],
        "/me/library?view=saved"
    );
    let followed = body(call(&app, "GET", "/me/library?view=saved", &cookie, "").await).await;
    assert!(followed.contains(&format!("action=\"/me/books/{book}/unfollow\"")));
    assert!(followed.contains("aria-pressed=\"true\""));
    let response = call(&app, "POST", &unfollow, &cookie, &payload).await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        response.headers()[header::LOCATION],
        "/me/library?view=saved"
    );
    assert_eq!(
        call(
            &app,
            "GET",
            "/me/library?view=saved&shelf_age=adult",
            &cookie,
            "",
        )
        .await
        .status(),
        StatusCode::FORBIDDEN,
    );
    assert!(html.contains(&format!("action=\"/me/library/{book}/preferences\"")));

    let all = call(&app, "GET", "/me/library?view=all", &cookie, "").await;
    assert_eq!(all.status(), StatusCode::OK);
    assert_eq!(all.headers()[header::CACHE_CONTROL], "no-store");
    let all = body(all).await;
    assert!(all.contains("Все книги библиотеки"));
    assert!(all.contains("Архив &lt;script&gt;"));
    assert!(all.contains("library-history-card\"><div class=\"library-book-art"));
    assert!(!all.contains(&format!("/covers/{book}/card.webp")));
    assert!(all.contains(r#"view=all&amp;layout=compact"#));
    let history = call(&app, "GET", "/me/library?view=history", &cookie, "").await;
    assert_eq!(history.status(), StatusCode::OK);
    assert_eq!(history.headers()[header::CACHE_CONTROL], "no-store");
    let history = body(history).await;
    assert!(history.contains("История завершения глав"));
    assert!(history.contains("Подтверждённых завершений пока нет"));
    assert!(history.contains(r#"view=history&amp;layout=compact"#));
    assert_eq!(
        call(
            &app,
            "GET",
            "/me/library?view=history&history_before=0",
            &cookie,
            "",
        )
        .await
        .status(),
        StatusCode::BAD_REQUEST,
    );
    let preference_path = format!("/me/library/{book}/preferences");
    let preference = format!("csrf_token={csrf}&reading_state=read&favorite=1");
    assert_eq!(
        call(
            &app,
            "POST",
            &preference_path,
            &cookie,
            "reading_state=read"
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(&app, "POST", &preference_path, &other_cookie, &preference)
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    let invalid = format!("csrf_token={csrf}&reading_state=unknown");
    assert_eq!(
        call(&app, "POST", &preference_path, &cookie, &invalid)
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        call(&app, "POST", &preference_path, &cookie, &preference)
            .await
            .status(),
        StatusCode::SEE_OTHER
    );
    let off = format!("csrf_token={csrf}&set_favorite=0");
    let on = format!("csrf_token={csrf}&set_favorite=1");
    assert_eq!(
        call(&app, "POST", &preference_path, &other_cookie, &off)
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&app, "POST", &preference_path, &cookie, "set_favorite=0")
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(&app, "POST", &preference_path, &cookie, &off)
            .await
            .status(),
        StatusCode::SEE_OTHER
    );
    let updated = body(call(&app, "GET", "/me/library?view=saved", &cookie, "").await).await;
    assert!(updated.contains("value=\"read\" selected"));
    assert!(updated.contains("name=\"set_favorite\" value=\"1\""));
    assert!(!updated.contains("name=\"favorite\" value=\"1\" checked"));
    assert_eq!(
        call(&app, "POST", &preference_path, &cookie, &on)
            .await
            .status(),
        StatusCode::SEE_OTHER
    );
    let filter = "/me/library?view=saved&shelf_q=%D0%90%D1%80%D1%85%D0%B8%D0%B2&shelf_state=read&shelf_favorite=1&shelf_age=basic&shelf_sort=title";
    let selected = call(&app, "GET", filter, &cookie, "").await;
    assert_eq!(selected.status(), StatusCode::OK);
    assert_eq!(selected.headers()[header::CACHE_CONTROL], "no-store");
    let html = body(selected).await;
    assert!(html.contains("Архив &lt;script&gt;"));
    assert!(html.contains("value=\"read\" selected"));
    assert!(html.contains("name=\"favorite\" value=\"1\" checked"));
    assert!(html.contains("&amp;shelf_state=read&amp;shelf_favorite=1"));
    assert!(html.contains(r#"value="title" selected"#));
    let favorite_page = body(
        call(
            &app,
            "GET",
            "/me/library?view=saved&shelf_favorite=1",
            &cookie,
            "",
        )
        .await,
    )
    .await;
    assert!(favorite_page.contains("shelf_favorite=1\" aria-current=\"page\""));
    assert!(favorite_page.contains("Архив &lt;script&gt;"));
    let counts = bookmarks
        .navigation_counts(reader, &session_token_digest(&token))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(counts.read, 1);
    assert_eq!(counts.favorite, 1);
    assert_eq!(counts.history, 0);
    assert!(favorite_page
        .contains(r#"data-library-count="favorite" aria-hidden="true" title="Всего">1</span>"#));
    let status_page = body(
        call(
            &app,
            "GET",
            "/me/library?view=saved&shelf_state=read",
            &cookie,
            "",
        )
        .await,
    )
    .await;
    assert!(status_page.contains("shelf_state=read\" aria-current=\"page\""));
    assert!(status_page.contains("Архив &lt;script&gt;"));
    assert!(html.contains("&amp;shelf_age=basic&amp;shelf_sort=title"));
    let empty = body(
        call(
            &app,
            "GET",
            "/me/library?view=saved&shelf_state=dropped",
            &cookie,
            "",
        )
        .await,
    )
    .await;
    let dropped =
        tor_reading::services::library::shelf::ShelfFilter::parse(None, Some("dropped"), None)
            .unwrap();
    let projection = bookmarks
        .list_shelf(
            reader,
            Some(&session_token_digest(&token)),
            30,
            None,
            &dropped,
        )
        .await
        .unwrap();
    assert!(projection.books.items.is_empty());
    assert!(projection.preferences.is_empty());
    assert!(empty.contains("Нет книг по заданным фильтрам"));
    assert!(empty.contains("Показано на странице: 0"));
    assert!(!empty.contains("class=\"library-shelf-card\""));
    assert_public_fixture_absent_from_shelf(&empty, book);
    let stranger = call(&app, "GET", filter, &other_cookie, "").await;
    assert_eq!(stranger.status(), StatusCode::OK);
    let stranger = body(stranger).await;
    assert!(stranger.contains("Показано на странице: 0"));
    assert!(stranger
        .contains(r#"data-library-count="saved" aria-hidden="true" title="Всего">0</span>"#));
    assert_eq!(
        bookmarks
            .navigation_counts(reader, &session_token_digest(&stranger_token))
            .await
            .unwrap(),
        None
    );
    assert!(!stranger.contains("class=\"library-shelf-card\""));
    assert_public_fixture_absent_from_shelf(&stranger, book);
    // Re-adding a saved title must not reset its manual preferences.
    bookmarks.add_book(reader, book).await.unwrap();
    let retained = body(call(&app, "GET", filter, &cookie, "").await).await;
    assert!(retained.contains("value=\"read\" selected"));
    assert!(retained.contains("name=\"favorite\" value=\"1\" checked"));

    pg(
        &url,
        &format!("UPDATE books SET access_level='adult' WHERE id={book}"),
    );
    let ineligible = body(call(&app, "GET", filter, &cookie, "").await).await;
    assert!(!ineligible.contains("Архив &lt;script&gt;"));
    assert!(!ineligible.contains(&format!("data-library-card-meta=\"{book}\"")));
    assert_eq!(
        bookmarks
            .navigation_counts(reader, &session_token_digest(&token))
            .await
            .unwrap()
            .unwrap()
            .saved,
        0
    );
    assert_eq!(
        call(&app, "POST", &preference_path, &cookie, &preference)
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    pg(
        &url,
        &format!("UPDATE books SET access_level='basic' WHERE id={book}"),
    );
    let restored = body(call(&app, "GET", filter, &cookie, "").await).await;
    assert!(restored.contains("name=\"favorite\" value=\"1\" checked"));

    // Marking a book as read must not create real reading/completion evidence.
    assert_eq!(
        pg(
            &url,
            &format!(
                "SELECT count(*) FROM reader_chapter_completions WHERE user_id={reader} AND book_id={book}"
            )
        ),
        "0"
    );

    pg(
        &url,
        &format!("UPDATE books SET lifecycle_status='pending_deletion' WHERE id={book}"),
    );
    let after = call(&app, "GET", "/me/library?view=saved", &cookie, "").await;
    assert_eq!(after.status(), StatusCode::OK);
    let page = body(after).await;
    assert!(page.contains("Ожидает удаления"));
    assert!(!page.contains(&format!("data-library-card-meta=\"{book}\"")));
    assert!(!page.contains("library-book-art__controls"));
    assert!(page.contains(&format!("href=\"/books/{book}\"")));
    assert!(page.contains("Архив &lt;script&gt;"));
    assert!(!page.contains("Архив <script>"));

    let json_response = call(&app, "GET", "/api/v1/me/library", &cookie, "").await;
    assert_eq!(json_response.status(), StatusCode::OK);
    let json = body(json_response).await;
    assert!(json.contains(&format!("\"book_id\":\"{book}\"")));
    assert!(json.contains("\"pending_deletion\":true"));
    let stranger = body(call(&app, "GET", "/me/library?view=saved", &other_cookie, "").await).await;
    assert!(!stranger.contains("Архив &lt;script&gt;"));
    assert!(
        !body(call(&app, "GET", "/me/library?view=saved", "", "").await)
            .await
            .contains("Архив &lt;script&gt;")
    );
    assert!(other > 0);

    let payload = format!("csrf_token={csrf}");
    assert_eq!(
        call(
            &app,
            "POST",
            &format!("/api/v1/me/library/{book}"),
            &other_cookie,
            &payload
        )
        .await
        .status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(
            &app,
            "POST",
            &format!("/api/v1/me/library/{book}"),
            &cookie,
            &payload
        )
        .await
        .status(),
        StatusCode::NOT_FOUND,
        "existing saved Book cannot be newly added during pending deletion"
    );

    pg(
        &url,
        &format!("UPDATE books SET admin_hold=TRUE WHERE id={book}"),
    );
    let held = body(call(&app, "GET", "/me/library?view=saved", &cookie, "").await).await;
    assert!(!held.contains("Архив &lt;script&gt;"));
    assert_eq!(
        bookmarks
            .navigation_counts(reader, &session_token_digest(&token))
            .await
            .unwrap()
            .unwrap()
            .all_books,
        0
    );
    assert_eq!(
        call(&app, "POST", &preference_path, &cookie, &preference)
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    pg(
        &url,
        &format!("UPDATE books SET admin_hold=FALSE WHERE id={book}"),
    );
    assert_eq!(
        call(
            &app,
            "POST",
            &format!("/me/library/{book}/remove"),
            &cookie,
            &payload
        )
        .await
        .status(),
        StatusCode::SEE_OTHER
    );
    let cleared = body(call(&app, "GET", "/api/v1/me/library", &cookie, "").await).await;
    assert!(!cleared.contains(&format!("\"book_id\":\"{book}\"")));
    // A real revoked session with an existing bookmark cannot update labels.
    // Use a dedicated public book, not a catalog row owned by another test.
    let revoked_book: i64 = pg(
        &url,
        &format!(
            "INSERT INTO books(source_identity,target_language,title,visibility,access_level)
             VALUES('ci:c08:revoked:{nonce}','ru','Revoked shelf fixture','public','basic')
             RETURNING id"
        ),
    )
    .parse()
    .unwrap();
    bookmarks.add_book(reader, revoked_book).await.unwrap();
    pg(
        &url,
        &format!("UPDATE sessions SET revoked_at=now() WHERE user_id={reader}"),
    );
    assert_eq!(
        bookmarks
            .navigation_counts(reader, &session_token_digest(&token))
            .await
            .unwrap(),
        None
    );
    let revoked = bookmarks
        .set_shelf_preference(
            reader,
            &session_token_digest(&token),
            revoked_book,
            tor_reading::services::library::shelf::ShelfPreference::default(),
        )
        .await;
    assert_eq!(
        revoked,
        Err(tor_reading::services::library::LibraryError::NotFound)
    );
    bookmarks.remove_book(reader, revoked_book).await.unwrap();
    pg(&url, &format!("DELETE FROM books WHERE id={revoked_book}"));
    pg(&url, &format!("DELETE FROM books WHERE id={book}"));
    pool.close().await;
}

#[tokio::test]
#[ignore = "requires disposable PostgreSQL tor_ci"]
async fn state02_pending_book_and_paid_preview_are_not_public_discovery() {
    let url = std::env::var("TEST_DATABASE_URL").expect("disposable PostgreSQL");
    assert!(url.ends_with("/tor_ci"), "no persistent database");
    let catalog = PgCatalog::connect(&url).await.unwrap();
    let pool = catalog.pool().clone();
    let accounts = PgAccounts::from_pool(pool.clone());
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let owner_token = generate_session_token();
    let reader_token = generate_session_token();
    let csrf = generate_session_token();
    let password = hash_password("State02Pending2027").unwrap();
    let owner = accounts
        .register_with_session(
            &format!("state02-owner-{nonce}@example.invalid"),
            "Pending owner",
            &password,
            &session_token_digest(&owner_token),
            NonZeroU32::new(3600).unwrap(),
        )
        .await
        .unwrap();
    let reader_id = accounts
        .register_with_session(
            &format!("state02-reader-{nonce}@example.invalid"),
            "Pending reader",
            &password,
            &session_token_digest(&reader_token),
            NonZeroU32::new(3600).unwrap(),
        )
        .await
        .unwrap();
    let book: i64 = pg(
        &url,
        &format!(
            "INSERT INTO books(source_identity,target_language,title,visibility,access_level,owner_user_id)
             VALUES('ci:state02:direct:{nonce}','ru','Pending direct book','public','basic',{owner})
             RETURNING id"
        ),
    )
    .parse()
    .unwrap();
    let chapter: i64 = pg(
        &url,
        &format!(
            "INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount)
             VALUES({book},1,'Published paid offer','public','paid',100) RETURNING id"
        ),
    )
    .parse()
    .unwrap();
    let version: i64 = pg(
        &url,
        &format!(
            "INSERT INTO chapter_versions(chapter_id,version_no,body_markdown)
             VALUES({chapter},1,'PRIVATE PAID BODY STATE02') RETURNING id"
        ),
    )
    .parse()
    .unwrap();
    pg(
        &url,
        &format!(
            "INSERT INTO chapter_publications(chapter_id,version_id) VALUES({chapter},{version});
             INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount)
             VALUES({book},2,'UNRELEASED STATE02 TITLE','draft','free',0)"
        ),
    );
    let free_chapter: i64 = pg(
        &url,
        &format!(
            "INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount)
             VALUES({book},3,'Pending free chapter','public','free',0) RETURNING id"
        ),
    )
    .parse()
    .unwrap();
    let free_version: i64 = pg(
        &url,
        &format!(
            "INSERT INTO chapter_versions(chapter_id,version_no,body_markdown)
             VALUES({free_chapter},1,'Exact pending FREE text') RETURNING id"
        ),
    )
    .parse()
    .unwrap();
    pg(
        &url,
        &format!(
            "INSERT INTO chapter_publications(chapter_id,version_id)
             VALUES({free_chapter},{free_version})"
        ),
    );
    let reader = PgReader::new(pool.clone());
    let app = tor_web::router_with_postgres_reading_auth(
        catalog,
        reader.clone(),
        accounts.clone(),
        false,
        ORIGIN.to_owned(),
    );
    let owner_cookie = format!("tor-dev-session={owner_token}; tor-dev-csrf={csrf}");
    let cookie = format!("tor-dev-session={reader_token}; tor-dev-csrf={csrf}");
    let start = format!(
        "csrf_token={csrf}&action=start&expected_revision=1&account_password=State02Pending2027"
    );
    assert_eq!(
        call(
            &app,
            "POST",
            &format!("/me/books/{book}/settings/delete"),
            &owner_cookie,
            &start,
        )
        .await
        .status(),
        StatusCode::SEE_OTHER
    );

    let direct = format!("/books/{book}");
    let paid = format!("/reader/{chapter}");
    let free = format!("/reader/{free_chapter}");
    let settings = format!("/me/books/{book}/settings?tab=access");
    let price_path = format!("/me/books/{book}/settings/chapter-price");
    let owner_page = body(call(&app, "GET", &direct, &owner_cookie, "").await).await;
    assert!(owner_page.contains(&settings));
    let pricing = call(&app, "GET", &settings, &owner_cookie, "").await;
    assert_eq!(pricing.status(), StatusCode::OK);
    let pricing = body(pricing).await;
    assert!(pricing.contains("name=\"price_pc\""));
    assert!(!pricing.contains("name=\"requested_level\""));
    assert!(!pricing.contains("name=\"guest_read_mode\""));
    assert!(!pricing.contains("name=\"target_team_id\""));
    assert_eq!(
        call(&app, "GET", &settings, &cookie, "").await.status(),
        StatusCode::NOT_FOUND
    );
    let price_form = format!("csrf_token={csrf}&access_save=true&expected_revision=0&price_pc=2");
    assert_eq!(
        call(&app, "POST", &price_path, &owner_cookie, &price_form)
            .await
            .status(),
        StatusCode::SEE_OTHER
    );
    assert_eq!(
        call(&app, "POST", &price_path, &owner_cookie, &price_form)
            .await
            .status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        pg(
            &url,
            &format!("SELECT chapter_price_override_minor FROM books WHERE id={book}")
        ),
        "200"
    );
    assert_eq!(
        pg(
            &url,
            &format!("SELECT price_amount FROM chapters WHERE id={chapter}")
        ),
        "100"
    );
    assert_eq!(
        call(&app, "GET", &free, "", "").await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&app, "GET", &direct, "", "").await.status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&app, "GET", &paid, "", "").await.status(),
        StatusCode::NOT_FOUND
    );
    assert!(reader
        .public_book_page(book as u64, 10, None)
        .await
        .unwrap()
        .is_none());
    assert!(reader
        .public_paid_chapter_preview(chapter as u64)
        .await
        .unwrap()
        .is_none());

    let response = call(&app, "GET", &direct, &cookie, "").await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(response.headers()["x-robots-tag"], "noindex, nofollow");
    let page = body(response).await;
    assert!(page.contains("Книга ожидает удаления"));
    assert!(page.contains("Published paid offer"));
    assert!(page.contains(&format!("/me/library/add/{book}")));
    assert!(!page.contains("UNRELEASED STATE02 TITLE"));
    assert!(!page.contains("PRIVATE PAID BODY STATE02"));
    assert!(!page.contains("property=\"og:title\""));

    let response = call(&app, "GET", &paid, &cookie, "").await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()["x-robots-tag"], "noindex, nofollow");
    assert!(!body(response).await.contains("PRIVATE PAID BODY STATE02"));

    let prompt = call(&app, "GET", &format!("/me/library/add/{book}"), &cookie, "").await;
    assert_eq!(prompt.status(), StatusCode::OK);
    assert!(body(prompt).await.contains("Pending direct book"));
    let payload = format!("csrf_token={csrf}");
    assert_eq!(
        call(
            &app,
            "POST",
            &format!("/me/library/{book}/save"),
            &cookie,
            &payload,
        )
        .await
        .status(),
        StatusCode::SEE_OTHER
    );
    let library = PgLibrary::new(pool.clone());
    let saved = library.list_books(reader_id, 10, None).await.unwrap();
    assert_eq!(saved.items.len(), 1);
    assert_eq!(
        pg(
            &url,
            &format!("SELECT count(*) FROM reader_saved_free_chapters WHERE user_id={reader_id}")
        ),
        "0"
    );
    let free_response = call(&app, "GET", &free, &cookie, "").await;
    assert_eq!(free_response.status(), StatusCode::OK);
    assert_eq!(free_response.headers()[header::CACHE_CONTROL], "no-store");
    assert_eq!(free_response.headers()["x-robots-tag"], "noindex, nofollow");
    let free_html = body(free_response).await;
    assert!(free_html.contains("Exact pending FREE text"));
    assert!(!free_html.contains("property=\"og:title\""));
    assert!(free_html.contains("data-free-progress-csrf="));
    let toc = format!("/api/v1/books/{book}/toc/window?around_chapter_id={free_chapter}&limit=2");
    assert_eq!(
        call(&app, "GET", &toc, "", "").await.status(),
        StatusCode::NOT_FOUND
    );
    let window = call(&app, "GET", &toc, &cookie, "").await;
    assert_eq!(window.status(), StatusCode::OK);
    assert_eq!(window.headers()["x-robots-tag"], "noindex, nofollow");
    let window: serde_json::Value = serde_json::from_str(&body(window).await).unwrap();
    assert_eq!(window["total_chapters"], 2);
    assert!(window["items"]
        .as_array()
        .unwrap()
        .iter()
        .all(|chapter| { chapter["title"] != "UNRELEASED STATE02 TITLE" }));
    let sync_path = format!("/api/v1/me/progress/free?chapter_id={free_chapter}");
    let progress = call(&app, "GET", &sync_path, &cookie, "").await;
    assert_eq!(progress.status(), StatusCode::OK);
    let initial: serde_json::Value = serde_json::from_str(&body(progress).await).unwrap();
    assert_eq!(initial["revision"], 0);
    let save = |offset: i32, revision: i64| {
        Request::builder()
            .method("PUT")
            .uri("/api/v1/me/progress/free")
            .header(header::ORIGIN, ORIGIN)
            .header(header::COOKIE, &cookie)
            .header(header::CONTENT_TYPE, "application/json")
            .header("x-csrf-token", &csrf)
            .body(Body::from(
                serde_json::json!({
                    "chapter_id": free_chapter.to_string(),
                    "version_id": free_version.to_string(),
                    "block_id": 1,
                    "char_offset": offset,
                    "expected_revision": revision,
                })
                .to_string(),
            ))
            .unwrap()
    };
    let saved_position = app.clone().oneshot(save(2, 0)).await.unwrap();
    assert_eq!(saved_position.status(), StatusCode::OK);
    let stored: serde_json::Value = serde_json::from_str(&body(saved_position).await).unwrap();
    assert_eq!(stored["revision"], 1);
    assert_eq!(
        app.clone().oneshot(save(3, 0)).await.unwrap().status(),
        StatusCode::CONFLICT
    );
    let restored = call(&app, "GET", &sync_path, &cookie, "").await;
    assert_eq!(restored.status(), StatusCode::OK);
    let restored: serde_json::Value = serde_json::from_str(&body(restored).await).unwrap();
    assert_eq!(restored["revision"], 1);
    assert_eq!(restored["char_offset"], 2);

    let manual_path = format!("/read/{free_chapter}/place");
    let manual = format!("csrf_token={csrf}&version_id={free_version}&block_index=1&char_offset=4");
    let response = call(&app, "POST", &manual_path, &cookie, &manual).await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    let restored = call(&app, "GET", &sync_path, &cookie, "").await;
    assert_eq!(restored.status(), StatusCode::OK);
    let restored: serde_json::Value = serde_json::from_str(&body(restored).await).unwrap();
    assert_eq!(restored["revision"], 2);
    assert_eq!(restored["char_offset"], 4);

    let progress = tor_reading::repositories::PgReadingProgress::new(pool.clone());
    let reader_digest = session_token_digest(&reader_token);
    let resumes = progress
        .continue_reading_for_session(reader_id, Some(&reader_digest))
        .await
        .unwrap();
    assert!(resumes.iter().any(|entry| {
        entry.book_id == book && entry.chapter_id == free_chapter && entry.block_index == 1
    }));
    assert!(progress
        .continue_reading(reader_id)
        .await
        .unwrap()
        .is_empty());
    assert!(progress
        .continue_reading_for_session(reader_id, Some(&session_token_digest(&owner_token)))
        .await
        .unwrap()
        .is_empty());
    let home = call(&app, "GET", "/me", &cookie, "").await;
    assert_eq!(home.status(), StatusCode::OK);
    assert!(body(home).await.contains(&format!("/read/{free_chapter}")));
    complete::verify(
        &app,
        &url,
        (reader_id, free_chapter, free_version),
        (&cookie, &csrf),
    )
    .await;
    assert_eq!(
        pg(
            &url,
            &format!(
                "SELECT version_id FROM reader_saved_free_chapters
                 WHERE user_id={reader_id} AND chapter_id={free_chapter}"
            )
        ),
        free_version.to_string()
    );
    assert_eq!(
        reader
            .public_chapter_for_session(
                free_chapter as u64,
                Some(&session_token_digest(&reader_token))
            )
            .await
            .unwrap(),
        None
    );
    pg(
        &url,
        &format!("UPDATE books SET visibility_status='blocked' WHERE id={book}"),
    );
    for path in [&direct, &paid, &free, &toc, &sync_path] {
        assert_eq!(
            call(&app, "GET", path, &cookie, "").await.status(),
            StatusCode::NOT_FOUND
        );
    }
    assert_eq!(
        app.clone().oneshot(save(5, 3)).await.unwrap().status(),
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&app, "POST", &manual_path, &cookie, &manual)
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    assert!(progress
        .continue_reading_for_session(reader_id, Some(&reader_digest))
        .await
        .unwrap()
        .is_empty());
    pg(
        &url,
        &format!("UPDATE books SET visibility_status='active' WHERE id={book}"),
    );
    assert!(accounts
        .revoke_session(&session_token_digest(&reader_token))
        .await
        .unwrap());
    assert_eq!(
        call(&app, "GET", &sync_path, &cookie, "").await.status(),
        StatusCode::UNAUTHORIZED
    );
    assert!(progress
        .continue_reading_for_session(reader_id, Some(&reader_digest))
        .await
        .unwrap()
        .is_empty());
    for path in [&direct, &paid, &free, &toc] {
        assert_eq!(
            call(&app, "GET", path, &cookie, "").await.status(),
            StatusCode::NOT_FOUND
        );
    }
    pool.close().await;
}
