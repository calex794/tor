//! H/UI-08: owner list, shared navigation and consistent logout CSRF.
use super::*;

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
    let page = send(app, request("GET", book_path, "", session, ORIGIN)).await;
    assert_eq!(page.status(), StatusCode::OK);
    assert_eq!(page.headers()[header::CACHE_CONTROL], "no-store");
    let csrf_cookie = cookie(&page, "tor-dev-csrf=");
    let token = csrf_cookie.split_once('=').unwrap().1;
    let html = body_of(page).await;
    assert!(html.contains("&lt;script&gt;"));
    assert!(!html.contains("<script>"));
    assert!(html.contains("href=\"/me/books\" aria-current=\"location\""));
    assert!(!html.contains("aria-current=\"page\""));
    assert!(
        html.find("id=\"author-book-chapters\"").unwrap()
            < html.find("id=\"author-book-settings\"").unwrap()
    );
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
    assert!(html.contains(&format!("href=\"{book_path}\"")));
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

/// A successful release returns to a current, owner-only review result;
/// the public route remains closed until site moderation approves the book.
pub(super) async fn publication_result(
    app: &Router,
    session: &str,
    book_path: &str,
    released: Response,
) {
    assert_eq!(released.status(), StatusCode::SEE_OTHER);
    let registration_path = format!("{book_path}/registration-status");
    assert_eq!(released.headers()[header::LOCATION], registration_path);
    let status = send(app, request("GET", &registration_path, "", session, ORIGIN)).await;
    assert_eq!(status.status(), StatusCode::OK);
    assert_eq!(status.headers()[header::CACHE_CONTROL], "no-store");
    let status_html = body_of(status).await;
    assert!(status_html.contains("Ожидает модерации"));
    assert!(status_html.contains("Вернуться к книге"));
    assert_eq!(
        send(app, request("GET", &registration_path, "", "", ORIGIN))
            .await
            .status(),
        StatusCode::UNAUTHORIZED
    );
    let public_path = book_path.strip_prefix("/me").expect("owner book path");
    assert_eq!(
        send(app, request("GET", public_path, "", "", ORIGIN))
            .await
            .status(),
        StatusCode::NOT_FOUND
    );
}

pub(super) async fn creation_related_selection(app: &Router, session: &str, target: i64) {
    let page = send(app, request("GET", "/me/books/new", "", session, ORIGIN)).await;
    assert_eq!(page.status(), StatusCode::OK);
    let csrf_cookie = cookie(&page, "tor-dev-csrf=");
    let html = body_of(page).await;
    assert!(html.contains("name=\"related_book_ids\""));
    assert!(html.contains("id=\"related-title-search\""));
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
    let valid = format!("{form}&related_book_ids={target}&chapter_price_override_minor=175");
    let created = send(app, request("POST", "/me/books", &valid, &cookies, ORIGIN)).await;
    assert_eq!(created.status(), StatusCode::SEE_OTHER);
    let location = created.headers()[header::LOCATION]
        .to_str()
        .unwrap()
        .to_owned();
    let replay = send(app, request("POST", "/me/books", &valid, &cookies, ORIGIN)).await;
    assert_eq!(replay.status(), StatusCode::SEE_OTHER);
    assert_eq!(replay.headers()[header::LOCATION], location.as_str());
    let settings = format!("{location}/settings");
    let price_page = send(app, request("GET", &settings, "", session, ORIGIN)).await;
    assert_eq!(price_page.status(), StatusCode::OK);
    let price_html = body_of(price_page).await;
    assert!(price_html.contains("Действующее значение: 175 коп."));
    let settings = format!("{location}/settings/related");
    let linked = send(app, request("GET", &settings, "", session, ORIGIN)).await;
    assert_eq!(linked.status(), StatusCode::OK);
    assert!(body_of(linked)
        .await
        .contains(&format!("href=\"/books/{target}\"")));
}
