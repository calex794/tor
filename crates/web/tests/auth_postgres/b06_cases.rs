//! H BKR-96: adding a new free chapter to a published book is one Save.
//! B-06's explicit release route remains for existing historical drafts.
use super::*;

pub(super) async fn publish_second_chapter(
    app: &Router,
    book_id: i64,
    book_path: &str,
    session: &str,
    author_cookies: &str,
) {
    let new_path = format!("/me/books/{book_id}/chapters/new");
    let page = send(app, request("GET", &new_path, "", author_cookies, ORIGIN)).await;
    assert_eq!(page.status(), StatusCode::OK);
    let page_html = body_of(page).await;
    assert!(page_html.contains("сразу после сохранения"));
    let csrf = csrf_token(&page_html);
    let command_key = page_html
        .split("name=\"command_key\" value=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap();
    let post_path = format!("/me/books/{book_id}/chapters");
    let payload = format!(
        "number=2&title=%D0%92%D1%82%D0%BE%D1%80%D0%B0%D1%8F&body=PUBLIC%20B06%20V1&command_key={command_key}&csrf_token={csrf}"
    );
    assert_eq!(
        send(app, request("POST", &post_path, &payload, session, ORIGIN))
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send(
            app,
            request(
                "POST",
                &post_path,
                &payload,
                author_cookies,
                "https://evil.example"
            )
        )
        .await
        .status(),
        StatusCode::FORBIDDEN
    );
    let saved = send(
        app,
        request("POST", &post_path, &payload, author_cookies, ORIGIN),
    )
    .await;
    assert_eq!(saved.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        send(
            app,
            request("POST", &post_path, &payload, author_cookies, ORIGIN)
        )
        .await
        .status(),
        StatusCode::SEE_OTHER,
        "a retried Save must not add a second public version"
    );
    let altered = payload.replace("PUBLIC%20B06%20V1", "CHANGED%20B06");
    assert_eq!(
        send(
            app,
            request("POST", &post_path, &altered, author_cookies, ORIGIN)
        )
        .await
        .status(),
        StatusCode::CONFLICT
    );

    let public = send(
        app,
        request("GET", &format!("/books/{book_id}"), "", "", ORIGIN),
    )
    .await;
    assert_eq!(public.status(), StatusCode::OK);
    let html = body_of(public).await;
    assert!(
        html.contains("Вторая"),
        "one Save must show the new free chapter"
    );
    let chapter_id = html
        .split("href=\"/reader/")
        .last()
        .expect("new public chapter reader link")
        .split('"')
        .next()
        .unwrap();
    assert!(!chapter_id.is_empty());
    let reader = send(
        app,
        request("GET", &format!("/reader/{chapter_id}"), "", "", ORIGIN),
    )
    .await;
    assert_eq!(reader.status(), StatusCode::OK);
    assert!(body_of(reader).await.contains("PUBLIC B06 V1"));

    let private = send(app, request("GET", book_path, "", author_cookies, ORIGIN)).await;
    assert_eq!(private.status(), StatusCode::OK);
    let private_html = body_of(private).await;
    assert!(!private_html.contains("Черновик (не виден читателям)"));
    // BKR-96 reopens the editor for an owner, but never the release form.
    for (suffix, expected) in [("edit", StatusCode::OK), ("release", StatusCode::NOT_FOUND)] {
        assert_eq!(
            send(
                app,
                request(
                    "GET",
                    &format!("/me/books/{book_id}/chapters/{chapter_id}/{suffix}"),
                    "",
                    author_cookies,
                    ORIGIN,
                ),
            )
            .await
            .status(),
            expected
        );
    }
}

/// BOOK-03/04: shared book URL, owner-only metadata, private response and
/// separate public reader TOC. Use the actual authenticated PG HTTP fixture.
pub(super) async fn owner_toc_view(app: &Router, book: i64, cookies: &str) {
    let path = format!("/books/{book}");
    let owner = send(app, request("GET", &path, "", cookies, ORIGIN)).await;
    assert_eq!(owner.status(), StatusCode::OK);
    let cache = owner.headers()[header::CACHE_CONTROL].to_str().unwrap();
    assert!(cache.contains("no-store"));
    let html = body_of(owner).await;
    assert!(html.contains("Управление главами"));
    assert!(html.contains(&format!("/me/books/{book}/settings")));
    assert!(html.contains("view=reader#chapters"));
    let public = send(app, request("GET", &path, "", "", ORIGIN)).await;
    assert_eq!(public.status(), StatusCode::OK);
    let html = body_of(public).await;
    assert!(!html.contains("Управление главами"));
    assert!(!html.contains("<!--BOOK_TOC_"));
    let reader = send(
        app,
        request("GET", &format!("{path}?view=reader"), "", cookies, ORIGIN),
    )
    .await;
    assert_eq!(reader.status(), StatusCode::OK);
    assert!(!body_of(reader).await.contains("Показаны все доступные вам главы"));
    let malformed = send(
        app,
        request("GET", &format!("{path}?author_after=0:1"), "", cookies, ORIGIN),
    )
    .await;
    assert_eq!(malformed.status(), StatusCode::BAD_REQUEST);
    let forced = send(
        app,
        request("GET", &format!("{path}?view=author"), "", "", ORIGIN),
    )
    .await;
    assert_eq!(forced.status(), StatusCode::OK);
    assert!(!body_of(forced).await.contains("Управление главами"));
}
