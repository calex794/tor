//! AUTH-READ: prepare initial and existing-book preferences without opening rollout.
use super::book_creation_fixture;
use super::{body, cookie, csrf_from_page, request, send, signup, ORIGIN};
use axum::http::{header, HeaderValue, StatusCode};
use std::time::{SystemTime, UNIX_EPOCH};
use tor_accounts::{
    repositories::PgAccounts,
    services::security::{generate_session_token, session_token_digest},
};
use tor_books::repositories::{book_members::PgBookMembers, postgres::PgAuthoring, PgCatalog};
use tor_contracts::{access::BookRole, guest_reading::GuestReadingPolicy};
use tor_reading::repositories::PgReader;
use tower::ServiceExt;

#[tokio::test]
#[ignore = "isolated, migrated PostgreSQL tor_ci"]
async fn owner_prepares_guest_preferences_on_private_draft_without_seo_or_activation() {
    let url = std::env::var("TEST_DATABASE_URL").expect("isolated test database");
    assert!(url.ends_with("/tor_ci"), "production forbidden");
    let catalog = PgCatalog::connect(&url).await.unwrap();
    let pool = catalog.pool();
    let accounts = PgAccounts::from_pool(pool.clone());
    let lookup = accounts.clone();
    let app = tor_web::router_with_postgres_reading_auth(
        catalog,
        PgReader::new(pool.clone()),
        accounts,
        false,
        ORIGIN.to_owned(),
    );
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let owner = signup(&app, &format!("guest-owner-{stamp}@example.invalid")).await;
    let translator = signup(&app, &format!("guest-translator-{stamp}@example.invalid")).await;
    let outsider = signup(&app, &format!("guest-outsider-{stamp}@example.invalid")).await;
    let owner_digest = session_token_digest(owner.split_once('=').unwrap().1);
    let owner_id = lookup
        .active_session_user(&owner_digest)
        .await
        .unwrap()
        .unwrap();
    let translator_id = lookup
        .active_session_user(&session_token_digest(translator.split_once('=').unwrap().1))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        book_creation_fixture::sql(
            &url,
            &format!("UPDATE users SET can_create_books=true WHERE id={owner_id} RETURNING id"),
        ),
        owner_id.to_string()
    );
    let new_page = send(&app, "GET", "/me/books/new", &owner, "").await;
    let csrf_cookie = cookie(&new_page, "tor-dev-csrf=");
    let csrf = csrf_from_page(&body(new_page).await);
    let owner_cookies = format!("{owner}; {csrf_cookie}");
    let command = generate_session_token();
    let creation = format!(
        "title=GuestEditor{stamp}&target_language=ru&command_key={command}&guest_read_mode=open&guest_open_through_chapter_no=10&guest_preview_percent=20&csrf_token={csrf}"
    );
    let created = send(&app, "POST", "/me/books", &owner_cookies, &creation).await;
    assert_eq!(created.status(), StatusCode::SEE_OTHER);
    let book_path = created.headers()[header::LOCATION]
        .to_str()
        .unwrap()
        .to_owned();
    let id: i64 = book_path.rsplit('/').next().unwrap().parse().unwrap();
    let settings = format!("{book_path}/settings");
    let save_path = format!("{settings}/guest-reading");
    let page = send(&app, "GET", &settings, &owner, "").await;
    assert_eq!(page.status(), StatusCode::OK);
    assert_eq!(page.headers()[header::CACHE_CONTROL], "no-store");
    let csrf_cookie = cookie(&page, "tor-dev-csrf=");
    let html = body(page).await;
    assert!(html.contains("name=\"guest_revision\" value=\"1\""));
    assert!(html.contains("name=\"access_save\" value=\"true\""));
    assert!(html.contains("step=\"1\" value=\"10\""));
    assert!(html.contains("value=\"20\" selected"));
    assert!(html.contains("value=\"login_preview\" disabled"));
    assert!(!html.contains("name=\"seo_index_owner\""));
    assert!(!html.contains("name=\"seo_enabled\""));
    let csrf = csrf_from_page(&html);
    let owner_cookies = format!("{owner}; {csrf_cookie}");
    let form = format!(
        "expected_revision=1&guest_read_mode=open&guest_open_through_chapter_no=15&guest_preview_percent=30&csrf_token={csrf}"
    );
    let forged = form.replace("guest_read_mode=open", "guest_read_mode=login_preview");
    assert_eq!(
        send(&app, "POST", &save_path, &owner_cookies, &forged)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    let invalid = form.replace("guest_preview_percent=30", "guest_preview_percent=15");
    assert_eq!(
        send(&app, "POST", &save_path, &owner_cookies, &invalid)
            .await
            .status(),
        StatusCode::BAD_REQUEST
    );
    let mut cross_origin = request("POST", &save_path, &owner_cookies, &form);
    cross_origin.headers_mut().insert(
        header::ORIGIN,
        HeaderValue::from_static("https://foreign.invalid"),
    );
    assert_eq!(
        app.clone().oneshot(cross_origin).await.unwrap().status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send(
            &app,
            "POST",
            &save_path,
            &owner_cookies,
            &form.replace(&csrf, "invalid")
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send(&app, "GET", &settings, &outsider, "").await.status(),
        StatusCode::NOT_FOUND
    );
    PgBookMembers::new(pool.clone())
        .add_collaborator(owner_id, id, translator_id, BookRole::Translator)
        .await
        .unwrap();
    let page = send(&app, "GET", &settings, &translator, "").await;
    assert_eq!(page.status(), StatusCode::OK);
    let other_cookie = cookie(&page, "tor-dev-csrf=");
    let other_html = body(page).await;
    assert!(!other_html.contains("name=\"guest_read_mode\""));
    let other_csrf = csrf_from_page(&other_html);
    let other_cookies = format!("{translator}; {other_cookie}");
    let other_form = form.replace(&csrf, &other_csrf);
    assert_eq!(
        send(&app, "POST", &save_path, &other_cookies, &other_form)
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
    let saved = send(&app, "POST", &save_path, &owner_cookies, &form).await;
    assert_eq!(saved.status(), StatusCode::SEE_OTHER);
    let repeated = send(&app, "POST", &save_path, &owner_cookies, &form).await;
    assert_eq!(repeated.status(), StatusCode::CONFLICT);
    assert_eq!(repeated.headers()[header::CACHE_CONTROL], "no-store");
    let html = body(repeated).await;
    assert!(html.contains("Ваш вариант уже сохранён"));
    assert!(!html.contains("name=\"guest_read_mode\""));
    let stale = form.replace("through_chapter_no=15", "through_chapter_no=27");
    let conflict = send(&app, "POST", &save_path, &owner_cookies, &stale).await;
    assert_eq!(conflict.status(), StatusCode::CONFLICT);
    assert_eq!(conflict.headers()[header::CACHE_CONTROL], "no-store");
    let html = body(conflict).await;
    assert!(html.contains("полностью до главы №15"));
    assert!(html.contains("step=\"1\" value=\"27\""));
    assert!(html.contains("name=\"expected_revision\" value=\"2\""));
    assert!(html.contains("value=\"login_preview\" disabled"));
    assert!(html.contains("type=\"checkbox\" required"));
    assert!(!html.contains("name=\"seo_enabled\""));
    let no_change = form.replace("expected_revision=1", "expected_revision=2");
    assert_eq!(
        send(&app, "POST", &save_path, &owner_cookies, &no_change)
            .await
            .status(),
        StatusCode::SEE_OTHER
    );
    let html = body(send(&app, "GET", &settings, &owner, "").await).await;
    assert!(html.contains("step=\"1\" value=\"15\""));
    assert!(html.contains("value=\"30\" selected"));
    assert!(html.contains("name=\"guest_revision\" value=\"2\""));
    let stored = PgAuthoring::new(pool)
        .preparable_guest_reading(owner_id, &owner_digest, id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(stored.revision, 2);
    assert_eq!(
        stored.policy,
        GuestReadingPolicy::from_db("open", 15, 30).unwrap()
    );
}
