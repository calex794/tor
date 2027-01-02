//! C-15: follow intent stays private to the signed-in reader and never grants access.
#![forbid(unsafe_code)]
use axum::{
    body::{to_bytes, Body},
    http::{header, Request, StatusCode},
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
use tor_reading::repositories::PgReader;
use tower::ServiceExt;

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
        .expect("psql client");
    assert!(
        output.status.success(),
        "SQL: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

async fn post(app: &Router, path: &str, cookies: &str, origin: &str, csrf: &str) -> StatusCode {
    post_fields(app, path, cookies, origin, csrf, "").await.status()
}

async fn post_fields(
    app: &Router,
    path: &str,
    cookies: &str,
    origin: &str,
    csrf: &str,
    fields: &str,
) -> axum::response::Response {
    let request = Request::builder()
        .method("POST")
        .uri(path)
        .header(header::COOKIE, cookies)
        .header(header::ORIGIN, origin)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(format!("csrf_token={csrf}{fields}")))
        .expect("request");
    app.clone().oneshot(request).await.expect("response")
}

async fn request_creator_unfollow(
    app: &Router,
    path: &str,
    cookies: &str,
    csrf: &str,
) -> i64 {
    let response = post_fields(app, path, cookies, ORIGIN, csrf, "").await;
    assert_eq!(response.status(), StatusCode::OK, "unfollow requires confirmation");
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let bytes = to_bytes(response.into_body(), 256 * 1024).await.unwrap();
    let markup = String::from_utf8_lossy(&bytes);
    assert!(markup.contains("Отписаться от переводчика?"));
    assert!(markup.contains("Ваш стаж подписки"));
    assert!(markup.contains("В течение 24 часов"));
    assert!(markup.contains(">Отмена</a>"));
    markup
        .split_once(r#"name="confirmed_period_id" value=""#)
        .expect("physical period bound to confirmation")
        .1
        .split('"')
        .next()
        .unwrap()
        .parse()
        .expect("numeric period id")
}

async fn confirm_creator_unfollow(
    app: &Router,
    path: &str,
    cookies: &str,
    csrf: &str,
    period: i64,
) -> StatusCode {
    post_fields(
        app,
        path,
        cookies,
        ORIGIN,
        csrf,
        &format!("&confirmed_period_id={period}"),
    )
    .await
    .status()
}

async fn read_state_post(
    app: &Router,
    chapter_id: i64,
    cookies: &str,
    origin: &str,
    csrf: &str,
    desired: &str,
) -> StatusCode {
    let request = Request::builder()
        .method("POST")
        .uri(format!("/me/updates/{chapter_id}/read-state"))
        .header(header::COOKIE, cookies)
        .header(header::ORIGIN, origin)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(format!("csrf_token={csrf}&state={desired}")))
        .expect("read-state request");
    app.clone()
        .oneshot(request)
        .await
        .expect("response")
        .status()
}

async fn followed_page(app: &Router, cookies: &str) -> String {
    let request = Request::builder()
        .uri("/me/library?view=updates")
        .header(header::COOKIE, cookies)
        .body(Body::empty())
        .expect("request");
    let response = app.clone().oneshot(request).await.expect("response");
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    String::from_utf8(
        to_bytes(response.into_body(), 1024 * 1024)
            .await
            .expect("body")
            .to_vec(),
    )
    .expect("UTF-8")
}

async fn dashboard_page(app: &Router, cookies: &str) -> String {
    let request = Request::builder()
        .uri("/me")
        .header(header::COOKIE, cookies)
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    String::from_utf8(
        to_bytes(response.into_body(), 1024 * 1024)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap()
}

async fn book_page(app: &Router, book_id: i64, cookies: &str) -> String {
    book_page_at(app, &format!("/books/{book_id}"), cookies).await
}

async fn book_page_at(app: &Router, path: &str, cookies: &str) -> String {
    let request = Request::builder()
        .uri(path)
        .header(header::COOKIE, cookies)
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    String::from_utf8(
        to_bytes(response.into_body(), 1024 * 1024)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap()
}

async fn author_chapter_page(
    app: &Router,
    book_id: i64,
    cookies: &str,
    after: Option<&str>,
) -> (StatusCode, String) {
    let path = match after {
        Some(cursor) => format!("/me/books/{book_id}?after={cursor}"),
        None => format!("/me/books/{book_id}"),
    };
    let request = Request::builder()
        .uri(path)
        .header(header::COOKIE, cookies)
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let content = String::from_utf8(
        to_bytes(response.into_body(), 1024 * 1024)
            .await
            .expect("bounded owner page")
            .to_vec(),
    )
    .unwrap();
    (status, content)
}

#[tokio::test]
#[ignore = "requires isolated PostgreSQL 18 tor_ci"]
async fn c_15_follow_is_idempotent_actor_scoped_and_not_an_entitlement() {
    let url = std::env::var("TEST_DATABASE_URL").expect("test database");
    assert!(url.ends_with("/tor_ci"), "no production");
    let catalog = PgCatalog::connect(&url).await.expect("pool");
    let pool = catalog.pool().clone();
    let accounts = PgAccounts::from_pool(pool.clone());
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let password = hash_password("C15FollowIsolated2026").unwrap();
    let first_token = generate_session_token();
    let second_token = generate_session_token();
    let csrf = generate_session_token();
    let first = accounts
        .register_with_session(
            &format!("c15-follow-1-{nonce}@tor-ci.example"),
            "Reader 1",
            &password,
            &session_token_digest(&first_token),
            NonZeroU32::new(3600).unwrap(),
        )
        .await
        .unwrap();
    let second = accounts
        .register_with_session(
            &format!("c15-follow-2-{nonce}@tor-ci.example"),
            "Reader 2",
            &password,
            &session_token_digest(&second_token),
            NonZeroU32::new(3600).unwrap(),
        )
        .await
        .unwrap();
    let public: i64 = pg(
        &url,
        &format!(
            "INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id,access_level)
         VALUES('ci:c15:follow:{nonce}','ru','Public','public',{first},'basic') RETURNING id"
        ),
    )
    .parse()
    .unwrap();
    let hidden: i64 = pg(
        &url,
        &format!(
            "INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id)
         VALUES('ci:c15:follow:hidden:{nonce}','ru','Hidden','draft',{first}) RETURNING id"
        ),
    )
    .parse()
    .unwrap();
    let app = tor_web::router_with_postgres_reading_auth(
        catalog,
        PgReader::new(pool.clone()),
        accounts,
        false,
        ORIGIN.to_owned(),
    );
    let one = format!("tor-dev-session={first_token}; tor-dev-csrf={csrf}");
    let two = format!("tor-dev-session={second_token}; tor-dev-csrf={csrf}");
    let guest_page = book_page(&app, public, "").await;
    let login = format!(
        "aria-label=\"Следить за книгой\" href=\"/login?next=/books/{public}\">Следить</a>"
    );
    assert!(guest_page.contains(&login));
    assert!(!guest_page.contains(&format!("action=\"/me/books/{public}/follow\"")));
    let expired = book_page(&app, public, "tor-dev-session=expired").await;
    assert!(expired.contains(&login));
    assert!(!expired.contains(&format!("action=\"/me/books/{public}/follow\"")));
    assert!(!guest_page.contains(&format!("/me/books/{public}/chapters/new")));
    assert!(!guest_page.contains("<!--BOOK_OWNER_"));
    let initial_page = book_page(&app, public, &one).await;
    assert!(initial_page.contains(&format!("action=\"/me/books/{public}/follow\"")));
    assert!(initial_page.contains(&format!("/me/books/{public}/chapters/new")));
    assert!(initial_page.contains(r#"class="book-owner-actions""#));
    assert!(initial_page.contains(&format!(r#"href="/me/books/{public}/settings""#)));
    assert!(initial_page.contains(&format!(r#"href="/books/{public}/stats""#)));
    assert!(initial_page.contains(&format!(r#"href="/me/books/{public}/issues""#)));
    assert!(!initial_page.contains(&format!(r#"href="/me/books/{public}/description""#)));
    assert!(!initial_page.contains(&format!(r#"href="/me/books/{public}""#)));
    let other_page = book_page(&app, public, &two).await;
    assert!(!other_page.contains(&format!("/me/books/{public}/chapters/new")));
    assert!(!other_page.contains("<!--BOOK_OWNER_"));
    for non_owner in [&guest_page, &expired, &other_page] {
        assert!(!non_owner.contains(r#"class="book-owner-actions""#));
        assert!(!non_owner.contains(&format!(r#"href="/me/books/{public}/settings""#)));
        assert!(!non_owner.contains(&format!(r#"href="/me/books/{public}/issues""#)));
    }
    assert!(initial_page.contains(&format!("value=\"{csrf}\"")));
    let follow = format!("/me/books/{public}/follow");
    let unfollow = format!("/me/books/{public}/unfollow");
    for _ in 0..2 {
        assert_eq!(
            post(&app, &follow, &one, ORIGIN, &csrf).await,
            StatusCode::SEE_OTHER
        );
    }
    let subscribed_page = book_page(&app, public, &one).await;
    assert!(subscribed_page.contains(&format!("action=\"/me/books/{public}/unfollow\"")));
    assert!(subscribed_page.contains("Отписаться от книги"));
    assert_eq!(
        pg(
            &url,
            &format!(
        "SELECT count(*) FROM reader_book_follows WHERE book_id={public} AND user_id={first}"
    )
        ),
        "1",
        "replay must not duplicate follows"
    );

    assert_eq!(
        post(&app, &follow, &one, "https://other.invalid", &csrf).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        post(&app, &follow, &one, ORIGIN, "forged").await,
        StatusCode::FORBIDDEN
    );
    let denied = post(&app, &follow, "", ORIGIN, &csrf).await;
    assert!(matches!(
        denied,
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
    ));
    assert_eq!(
        post(
            &app,
            &format!("/me/books/{hidden}/follow"),
            &one,
            ORIGIN,
            &csrf
        )
        .await,
        StatusCode::NOT_FOUND
    );

    assert_eq!(
        post(&app, &follow, &two, ORIGIN, &csrf).await,
        StatusCode::SEE_OTHER
    );
    assert_eq!(
        pg(
            &url,
            &format!("SELECT count(*) FROM reader_book_follows WHERE book_id={public}")
        ),
        "2"
    );
    // Canonical first release after both explicit follows: no GET or
    // library-save action implicitly creates the notification.
    let chapter: i64 = pg(
        &url,
        &format!(
            "INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount)
             VALUES({public},1,'Новая глава','public','free',0) RETURNING id"
        ),
    )
    .parse()
    .unwrap();
    let version: i64 = pg(
        &url,
        &format!(
            "INSERT INTO chapter_versions(chapter_id,version_no,body_markdown)
             VALUES({chapter},1,'Текст') RETURNING id"
        ),
    )
    .parse()
    .unwrap();
    pg(
        &url,
        &format!(
            "INSERT INTO chapter_publications(chapter_id,version_id)
             VALUES({chapter},{version})"
        ),
    );
    pg(
        &url,
        &format!(
            "INSERT INTO chapter_first_release_events(chapter_id,version_id)
             VALUES({chapter},{version})"
        ),
    );
    // B-02: only the real owner sees a direct edit action on published free chapters.
    let owner_after_release = book_page(&app, public, &one).await;
    assert!(owner_after_release.contains(&format!("/me/books/{public}/chapters/{chapter}/edit")));
    let other_after_release = book_page(&app, public, &two).await;
    assert!(!other_after_release.contains(&format!("/me/books/{public}/chapters/{chapter}/edit")));
    assert!(!other_after_release.contains("<!--BOOK_OWNER_"));
    let first_feed = followed_page(&app, &one).await;
    assert!(first_feed.contains("Новая глава"));
    assert!(first_feed.contains(&format!("/me/updates/{chapter}/read-state")));
    assert!(first_feed.contains("Отметить прочитанной"));
    assert!(followed_page(&app, &two)
        .await
        .contains("Отметить прочитанной"));
    assert!(dashboard_page(&app, &one)
        .await
        .contains("Новые главы подписок: 1"));
    assert!(dashboard_page(&app, &two)
        .await
        .contains("Новые главы подписок: 1"));

    assert_eq!(
        read_state_post(&app, chapter, &one, "https://wrong.invalid", &csrf, "read").await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        read_state_post(&app, chapter, &one, ORIGIN, "wrong", "read").await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        read_state_post(&app, chapter, &one, ORIGIN, &csrf, "invalid").await,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        read_state_post(&app, chapter, "", ORIGIN, &csrf, "read").await,
        StatusCode::FORBIDDEN
    );
    for _ in 0..2 {
        assert_eq!(
            read_state_post(&app, chapter, &one, ORIGIN, &csrf, "read").await,
            StatusCode::SEE_OTHER
        );
    }
    let first_read = followed_page(&app, &one).await;
    assert!(first_read.contains("Отметить непрочитанной"));
    assert!(!dashboard_page(&app, &one)
        .await
        .contains("Новые главы подписок: 1"));
    assert!(dashboard_page(&app, &two)
        .await
        .contains("Новые главы подписок: 1"));
    assert!(followed_page(&app, &two)
        .await
        .contains("Отметить прочитанной"));
    assert_eq!(
        pg(
            &url,
            &format!(
                "SELECT count(*) FROM reader_follow_notification_reads
                 WHERE user_id={first} AND chapter_id={chapter}"
            )
        ),
        "1",
        "read acknowledgements are unique per follower and chapter"
    );
    assert_eq!(
        read_state_post(&app, chapter, &one, ORIGIN, &csrf, "unread").await,
        StatusCode::SEE_OTHER
    );
    assert!(followed_page(&app, &one)
        .await
        .contains("Отметить прочитанной"));
    assert!(dashboard_page(&app, &one)
        .await
        .contains("Новые главы подписок: 1"));
    assert_eq!(
        pg(
            &url,
            &format!(
                "SELECT count(*) FROM reader_follow_notification_reads
                 WHERE user_id={first} AND chapter_id={chapter}"
            )
        ),
        "0"
    );

    assert_eq!(
        post(&app, &unfollow, &one, ORIGIN, &csrf).await,
        StatusCode::SEE_OTHER
    );
    assert_eq!(
        post(&app, &unfollow, &one, ORIGIN, &csrf).await,
        StatusCode::SEE_OTHER,
        "unfollow must be idempotent"
    );
    assert_eq!(
        read_state_post(&app, chapter, &one, ORIGIN, &csrf, "read").await,
        StatusCode::NOT_FOUND,
        "unfollowed readers cannot change old notification markers"
    );
    assert!(!dashboard_page(&app, &one)
        .await
        .contains("Новые главы подписок: 1"));
    let unsubscribed_page = book_page(&app, public, &one).await;
    assert!(unsubscribed_page.contains(&format!("action=\"/me/books/{public}/follow\"")));
    assert_eq!(
        pg(
            &url,
            &format!("SELECT user_id FROM reader_book_follows WHERE book_id={public}")
        ),
        second.to_string(),
        "one reader cannot delete another reader's follow"
    );
    assert_eq!(
        pg(
            &url,
            &format!(
        "SELECT count(*) FROM reader_chapter_completions WHERE user_id IN ({first},{second})"
    )
        ),
        "0",
        "following a book must not mark chapters read"
    );
    // B-12: a 502-chapter book retains its entire private author TOC.
    // Only one chapter is public; 501 extra drafts must not leak to readers.
    pg(
        &url,
        &format!(
            "INSERT INTO chapters(book_id,chapter_no,title,visibility,access_level,price_amount)
             SELECT {public}, n, 'Черновик ' || n::text, 'draft', 'free', 0
             FROM generate_series(2,502) AS n"
        ),
    );
    let (foreign_status, foreign_page) = author_chapter_page(&app, public, &two, None).await;
    assert_eq!(foreign_status, StatusCode::NOT_FOUND);
    assert!(!foreign_page.contains("Черновик 502"));
    let (bad_status, _) = author_chapter_page(&app, public, &one, Some("2:0")).await;
    assert_eq!(bad_status, StatusCode::BAD_REQUEST);
    let (bad_status, _) = author_chapter_page(&app, public, &one, Some("2:xyz")).await;
    assert_eq!(bad_status, StatusCode::BAD_REQUEST);

    let legacy = author_chapter_page(&app, public, &one, None).await;
    assert_eq!(legacy.0, StatusCode::SEE_OTHER);
    let mut path = format!("/books/{public}?limit=100");
    let mut pages = 0;
    let mut seen = 0;
    loop {
        let html = book_page_at(&app, &path, &one).await;
        let count = html.matches(" owner-toc-row\"").count();
        assert!(count > 0 && count <= 100, "bounded author page");
        seen += count;
        pages += 1;
        if let Some(cursor) = html
            .split(&format!("/books/{public}?limit=100&amp;after="))
            .nth(1)
            .and_then(|tail| tail.split_once("#chapters\""))
            .map(|(cursor, _)| cursor)
        {
            assert!(pages <= 6, "cursor must advance, not loop");
            assert!(html.contains("Следующие главы"));
            path = format!("/books/{public}?limit=100&after={cursor}");
        } else {
            assert!(html.contains("Черновик 502"));
            break;
        }
    }
    assert_eq!(pages, 6);
    assert_eq!(
        seen, 502,
        "502 chapters through stable private keyset pages"
    );
    let guest = author_chapter_page(&app, public, "", None).await;
    assert_eq!(guest.0, StatusCode::SEE_OTHER);

    // S020: the POST route must recheck age, even when a reader submits a
    // stale follow form or constructs a Book ID without visiting its page.
    // A follow is not a purchase and must never grant reading access.
    let restricted: i64 = pg(
        &url,
        &format!(
            "INSERT INTO books(source_identity,target_language,title,visibility,owner_user_id,access_level)
             VALUES('ci:s020:follow:{nonce}','ru','Tier-gated Book','public',{first},'adult')
             RETURNING id"
        ),
    )
    .parse()
    .unwrap();
    let restricted_follow = format!("/me/books/{restricted}/follow");
    let restricted_unfollow = format!("/me/books/{restricted}/unfollow");
    assert_eq!(
        post(&app, &restricted_follow, &two, ORIGIN, &csrf).await,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        pg(
            &url,
            &format!("SELECT COUNT(*) FROM reader_book_follows WHERE book_id={restricted}")
        ),
        "0"
    );
    pg(
        &url,
        &format!("UPDATE users SET adult_enabled=TRUE WHERE id={second}"),
    );
    assert_eq!(
        post(&app, &restricted_follow, &two, ORIGIN, &csrf).await,
        StatusCode::SEE_OTHER
    );
    pg(
        &url,
        &format!("UPDATE users SET adult_enabled=FALSE WHERE id={second}"),
    );
    assert_eq!(
        post(&app, &restricted_follow, &two, ORIGIN, &csrf).await,
        StatusCode::NOT_FOUND,
        "an old follow intent cannot bypass revoked adult consent"
    );
    assert_eq!(
        post(&app, &restricted_unfollow, &two, ORIGIN, &csrf).await,
        StatusCode::SEE_OTHER,
        "removal of a preexisting follow remains available after revocation"
    );
    pg(
        &url,
        &format!("UPDATE books SET access_level='pro_adult' WHERE id={restricted}"),
    );
    assert_eq!(
        post(&app, &restricted_follow, &two, ORIGIN, &csrf).await,
        StatusCode::NOT_FOUND
    );
    pg(
        &url,
        &format!(
            "INSERT INTO user_level_grants(user_id,level,source,is_active)
             VALUES({second},'pro_adult','moderation',TRUE)"
        ),
    );
    assert_eq!(
        post(&app, &restricted_follow, &two, ORIGIN, &csrf).await,
        StatusCode::SEE_OTHER
    );
    pg(
        &url,
        &format!("UPDATE user_level_grants SET is_active=FALSE WHERE user_id={second}"),
    );
    assert_eq!(
        post(&app, &restricted_follow, &two, ORIGIN, &csrf).await,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        post(&app, &restricted_unfollow, &two, ORIGIN, &csrf).await,
        StatusCode::SEE_OTHER
    );
    pg(
        &url,
        &format!("UPDATE books SET access_level=NULL WHERE id={restricted}"),
    );
    assert_eq!(
        post(&app, &restricted_follow, &two, ORIGIN, &csrf).await,
        StatusCode::NOT_FOUND
    );
    // The site administrator's separately active global role bypasses the
    // age tier. Book moderators and ordinary owners receive no such bypass.
    pg(
        &url,
        &format!(
            "INSERT INTO account_roles(user_id,role,is_active)
             VALUES({first},'administrator',TRUE)"
        ),
    );
    assert_eq!(
        post(&app, &restricted_follow, &one, ORIGIN, &csrf).await,
        StatusCode::SEE_OTHER
    );
    pg(
        &url,
        &format!("UPDATE account_roles SET is_active=FALSE WHERE user_id={first}"),
    );
    assert_eq!(
        post(&app, &restricted_follow, &one, ORIGIN, &csrf).await,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        post(&app, &restricted_unfollow, &one, ORIGIN, &csrf).await,
        StatusCode::SEE_OTHER
    );
    assert_eq!(
        pg(
            &url,
            &format!("SELECT COUNT(*) FROM reader_book_follows WHERE book_id={restricted}")
        ),
        "0"
    );
    // Defence in depth: an already-suspended user cannot create a follow
    // even through a future internal caller without a web-session check.
    pg(
        &url,
        &format!("UPDATE books SET access_level='basic' WHERE id={restricted}"),
    );
    pg(
        &url,
        &format!("UPDATE users SET account_state='suspended' WHERE id={first}"),
    );
    assert_eq!(
        tor_reading::repositories::PgBookFollows::new(pool.clone())
            .follow(first, restricted)
            .await,
        Err(tor_reading::repositories::FollowError::NotFound)
    );

    // CI drops its isolated tor_ci database; deleting these owned books
    // manually would bypass the ownership lifecycle and violate RESTRICT FKs.
    pool.close().await;
}

async fn c17_settings_page(app: &Router, cookies: &str) -> String {
    let request = Request::builder()
        .uri("/me/notification-settings")
        .header(header::COOKIE, cookies)
        .body(Body::empty())
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    String::from_utf8(
        to_bytes(response.into_body(), 1024 * 1024)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap()
}

async fn c17_change_mode(
    app: &Router,
    cookies: &str,
    origin: &str,
    csrf: &str,
    mode: &str,
) -> StatusCode {
    let request = Request::builder()
        .method("POST")
        .uri("/me/notification-settings")
        .header(header::COOKIE, cookies)
        .header(header::ORIGIN, origin)
        .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(Body::from(format!(
            "csrf_token={csrf}&delivery_mode={mode}"
        )))
        .unwrap();
    app.clone().oneshot(request).await.unwrap().status()
}

#[tokio::test]
#[ignore = "requires isolated PostgreSQL 18 tor_ci"]
async fn c_17_settings_are_private_and_cannot_be_changed_by_another_reader() {
    use tor_reading::repositories::{DeliveryMode, PgNotificationPreferences};
    let url = std::env::var("TEST_DATABASE_URL").expect("test database");
    assert!(url.ends_with("/tor_ci"), "production database forbidden");
    let catalog = PgCatalog::connect(&url).await.unwrap();
    let pool = catalog.pool().clone();
    let accounts = PgAccounts::from_pool(pool.clone());
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let password = hash_password("C17DeliveryPreferences2026").unwrap();
    let first_token = generate_session_token();
    let second_token = generate_session_token();
    let csrf = generate_session_token();
    let first = accounts
        .register_with_session(
            &format!("c17-preference-1-{nonce}@tor-ci.example"),
            "Reader 1",
            &password,
            &session_token_digest(&first_token),
            NonZeroU32::new(3600).unwrap(),
        )
        .await
        .unwrap();
    let second = accounts
        .register_with_session(
            &format!("c17-preference-2-{nonce}@tor-ci.example"),
            "Reader 2",
            &password,
            &session_token_digest(&second_token),
            NonZeroU32::new(3600).unwrap(),
        )
        .await
        .unwrap();
    let app = tor_web::router_with_postgres_reading_auth(
        catalog,
        PgReader::new(pool.clone()),
        accounts,
        false,
        ORIGIN.to_owned(),
    );
    let one = format!("tor-dev-session={first_token}; tor-dev-csrf={csrf}");
    let two = format!("tor-dev-session={second_token}; tor-dev-csrf={csrf}");
    assert!(dashboard_page(&app, &one)
        .await
        .contains("/me/notification-settings"));
    let page = c17_settings_page(&app, &one).await;
    assert!(page.contains("value=\"disabled\" checked"));
    assert!(page.contains("пока не подключена"));
    assert!(c17_settings_page(&app, &two)
        .await
        .contains("value=\"disabled\" checked"));
    assert_eq!(
        c17_change_mode(&app, &one, "https://wrong.invalid", &csrf, "daily_digest").await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        c17_change_mode(&app, &one, ORIGIN, "wrong", "daily_digest").await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        c17_change_mode(&app, "", ORIGIN, &csrf, "daily_digest").await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        c17_change_mode(&app, &one, ORIGIN, &csrf, "invalid").await,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        c17_change_mode(&app, &one, ORIGIN, &csrf, "daily_digest").await,
        StatusCode::SEE_OTHER
    );
    let prefs = PgNotificationPreferences::new(pool.clone());
    assert_eq!(
        prefs.delivery_preference(first).await.unwrap(),
        DeliveryMode::DailyDigest
    );
    assert_eq!(
        prefs.delivery_preference(second).await.unwrap(),
        DeliveryMode::Disabled
    );
    assert!(c17_settings_page(&app, &one)
        .await
        .contains("value=\"daily_digest\" checked"));
    assert!(c17_settings_page(&app, &two)
        .await
        .contains("value=\"disabled\" checked"));
    assert_eq!(
        c17_change_mode(&app, &one, ORIGIN, &csrf, "immediate").await,
        StatusCode::SEE_OTHER
    );
    assert_eq!(
        prefs.delivery_preference(first).await.unwrap(),
        DeliveryMode::Immediate
    );
    assert_eq!(
        c17_change_mode(&app, &one, ORIGIN, &csrf, "smart_time").await,
        StatusCode::SEE_OTHER
    );
    assert_eq!(
        prefs.delivery_preference(first).await.unwrap(),
        DeliveryMode::SmartTime
    );
    assert!(c17_settings_page(&app, &one)
        .await
        .contains("value=\"smart_time\" checked"));
    assert!(c17_settings_page(&app, &two)
        .await
        .contains("value=\"disabled\" checked"));
    assert_eq!(
        c17_change_mode(&app, &one, ORIGIN, &csrf, "disabled").await,
        StatusCode::SEE_OTHER
    );
    assert_eq!(
        prefs.delivery_preference(first).await.unwrap(),
        DeliveryMode::Disabled
    );
    pool.close().await;
}

#[path = "book_follow_http_pg/s018_email_proof_http_pg.rs"]
mod s018_email_proof;

#[path = "book_follow_http_pg/s014_profile_follow.rs"]
mod s014_profile_follow;

#[path = "book_follow_http_pg/s020_creator_follow_age.rs"]
mod s020_creator_follow_age;
