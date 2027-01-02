//! Creation permission: real live administrator POST, same-session grant/revoke.
#[path = "book_creation_permission/account_tabs.rs"]
mod account_tabs;
#[path = "../support/book_creation_fixture.rs"]
mod book_creation_fixture;
use super::*;
use std::num::NonZeroU32;
use tor_accounts::services::security::{
    generate_session_token, hash_password, session_token_digest,
};

async fn change(
    app: &Router,
    cookies: &str,
    target: i64,
    csrf: &str,
    expected: bool,
    enabled: bool,
    origin: &str,
) -> Response {
    let checked = if enabled { "&enabled=1" } else { "" };
    let form = format!("user_id={target}&expected={expected}&csrf_token={csrf}{checked}");
    send(app, request("POST", "/odmen/users", &form, cookies, origin)).await
}

pub(super) async fn grant_and_verify(
    app: &Router,
    lookup: &PgAccounts,
    session: &str,
    private_html: &str,
) {
    let url = std::env::var("TEST_DATABASE_URL").expect("disposable PostgreSQL");
    let user_digest = session_token_digest(session.split_once('=').unwrap().1);
    let target = lookup
        .active_session_user(&user_digest)
        .await
        .unwrap()
        .unwrap();
    assert!(!private_html.contains(r#"href="/me/books/new""#));
    assert!(!lookup.book_creation_allowed(target).await.unwrap());
    let user_page = send(app, request("GET", "/me/books/new", "", session, ORIGIN)).await;
    assert_eq!(user_page.status(), StatusCode::FORBIDDEN);
    let user_page = send(app, request("GET", "/me/books", "", session, ORIGIN)).await;
    let user_csrf_cookie = cookie(&user_page, "tor-dev-csrf=");
    let user_csrf = user_csrf_cookie.split_once('=').unwrap().1;
    let user_cookies = format!("{session}; {user_csrf_cookie}");
    let form = format!(
        "title=Denied+draft&target_language=ru&command_key={}&csrf_token={user_csrf}",
        "a".repeat(43)
    );
    let response = send(
        app,
        request("POST", "/me/books", &form, &user_cookies, ORIGIN),
    )
    .await;
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    let metadata = format!("url=https%3A%2F%2Ftl.rulate.ru%2Fbook%2F123&csrf_token={user_csrf}");
    let denied = send(
        app,
        request(
            "POST",
            "/me/books/metadata-preview",
            &metadata,
            &user_cookies,
            ORIGIN,
        ),
    )
    .await;
    assert_eq!(denied.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        change(app, &user_cookies, target, user_csrf, false, true, ORIGIN)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );

    let admin_token = generate_session_token();
    let admin_digest = session_token_digest(&admin_token);
    let admin = lookup
        .register_with_session(
            &format!("creation-admin-{target}@example.test"),
            "Creation permission administrator",
            &hash_password("CreationPermissionFixture2026").unwrap(),
            &admin_digest,
            NonZeroU32::new(3600).unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        book_creation_fixture::sql(
            &url,
            &format!("INSERT INTO account_roles(user_id,role,is_active) VALUES({admin},'administrator',true) RETURNING user_id"),
        ),
        admin.to_string()
    );
    let admin_session = format!("tor-dev-session={admin_token}");
    assert!(lookup.book_creation_allowed(admin).await.unwrap());

    // Default list, partial case-insensitive search, exact ID and live ACL.
    for (cookies, status) in [
        ("", StatusCode::UNAUTHORIZED),
        (session, StatusCode::FORBIDDEN),
    ] {
        let response = send(app, request("GET", "/odmen/users", "", cookies, ORIGIN)).await;
        assert_eq!(response.status(), status);
    }
    let response = send(
        app,
        request("GET", "/odmen/users", "", &admin_session, ORIGIN),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let table = body_of(response).await;
    assert!(table.contains("admin-users-table"));
    assert!(table.contains(r#"href="/odmen/mail/groups""#));
    assert!(table.contains(r#"href="/odmen/mail/book-rooms""#));
    assert!(table.contains(&format!(r#"data-user-id="{admin}""#)));
    assert!(table.contains("Последний вход (МСК)"));
    assert!(!table.contains("name=\"enabled\""));
    assert!(!table.contains(&format!("creation-admin-{target}@example.test")));

    let response = send(
        app,
        request(
            "GET",
            "/odmen/users?q=PERMISSION%20ADMIN&role=administrator&creation=yes&size=20",
            "",
            &admin_session,
            ORIGIN,
        ),
    )
    .await;
    assert_eq!(response.status(), StatusCode::OK);
    let filtered = body_of(response).await;
    assert!(filtered.contains(&format!(r#"data-user-id="{admin}""#)));
    assert!(!filtered.contains(&format!(r#"data-user-id="{target}""#)));

    let list_path = format!("/odmen/users?q={target}&size=20");
    let response = send(app, request("GET", &list_path, "", &admin_session, ORIGIN)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let table = body_of(response).await;
    assert!(table.contains(&format!(r#"data-user-id="{target}""#)));
    assert!(!table.contains(&format!(r#"data-user-id="{admin}""#)));
    assert!(!table.contains("name=\"enabled\""));

    let main_path = format!("/odmen/users?user_id={target}&tab=main&q={target}&size=50");
    let response = send(app, request("GET", &main_path, "", &admin_session, ORIGIN)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let main = body_of(response).await;
    assert!(main.contains("admin-user-facts"));
    assert!(main.contains(&format!("/odmen/users?q={target}&amp;size=50")));
    assert!(!main.contains("name=\"enabled\""));
    assert_eq!(
        book_creation_fixture::sql(
            &url,
            &format!(
                "SELECT EXISTS(SELECT 1 FROM social_mail_admin_access_audit
                 WHERE admin_user_id={admin} AND action='search_mail_users'
                   AND result_count=1)"
            ),
        ),
        "t"
    );

    let page = send(
        app,
        request(
            "GET",
            &format!("/odmen/users?q={target}"),
            "",
            &admin_session,
            ORIGIN,
        ),
    )
    .await;
    assert_eq!(page.status(), StatusCode::OK);
    let csrf_cookie = cookie(&page, "tor-dev-csrf=");
    let html = body_of(page).await;
    assert!(html.contains("Разрешить создание книг"));
    assert!(!html.contains(r#"name="enabled" value="1" checked"#));
    let csrf = csrf_token(&html);
    let admin_cookies = format!("{admin_session}; {csrf_cookie}");
    assert_eq!(
        change(
            app,
            &admin_cookies,
            target,
            csrf,
            false,
            true,
            "https://evil.example"
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    let rights_path = format!("/odmen/users?q={target}&size=50&user_id={target}&tab=rights");
    let response = send(
        app,
        request(
            "POST",
            &rights_path,
            &format!("user_id={target}&expected=false&enabled=1&csrf_token={csrf}"),
            &admin_cookies,
            ORIGIN,
        ),
    )
    .await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        response.headers()[header::LOCATION].to_str().unwrap(),
        rights_path
    );
    assert!(lookup.book_creation_allowed(target).await.unwrap());
    assert_eq!(
        send(app, request("GET", "/me/books/new", "", session, ORIGIN))
            .await
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        change(app, &admin_cookies, target, csrf, true, false, ORIGIN)
            .await
            .status(),
        StatusCode::SEE_OTHER
    );
    assert_eq!(
        send(
            app,
            request("POST", "/me/books", &form, &user_cookies, ORIGIN)
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        change(app, &admin_cookies, target, csrf, false, true, ORIGIN)
            .await
            .status(),
        StatusCode::SEE_OTHER
    );
    let audit = book_creation_fixture::sql(
        &url,
        &format!("SELECT string_agg(enabled::text, ',' ORDER BY id) FROM account_book_creation_events WHERE user_id={target} AND changed_by={admin}"),
    );
    assert_eq!(audit, "true,false,true");
    let history_path = format!("/odmen/users?user_id={target}&tab=history");
    let response = send(app, request("GET", &history_path, "", &admin_cookies, ORIGIN)).await;
    assert_eq!(response.status(), StatusCode::OK);
    let history = body_of(response).await;
    assert!(history.contains("admin-user-history"));
    assert!(history.contains("Создание книг разрешено"));
    assert!(history.contains("Создание книг запрещено"));
    assert!(history.contains("Время (МСК)"));
    assert_eq!(
        send(app, request("GET", &history_path, "", session, ORIGIN)).await.status(),
        StatusCode::FORBIDDEN
    );
    let invalid = format!("{history_path}&history_before=1.9.1");
    assert_eq!(
        send(app, request("GET", &invalid, "", &admin_cookies, ORIGIN)).await.status(),
        StatusCode::BAD_REQUEST
    );
    account_tabs::verify(
        app,
        lookup,
        &url,
        admin,
        &admin_digest,
        &admin_cookies,
        csrf,
    )
    .await;
    // This isolated bootstrap must not affect later administrator fixtures.
    book_creation_fixture::sql(
        &url,
        &format!("UPDATE account_roles SET is_active=false WHERE user_id={admin} AND role='administrator'"),
    );
    let denied = send(
        app,
        request("GET", "/odmen/users", "", &admin_session, ORIGIN),
    )
    .await;
    assert_eq!(denied.status(), StatusCode::FORBIDDEN);
    let denied = send(
        app,
        request("GET", &history_path, "", &admin_session, ORIGIN),
    )
    .await;
    assert_eq!(denied.status(), StatusCode::FORBIDDEN);
}
