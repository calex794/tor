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
pub(super) async fn owner_toc_view(app: &Router, book: i64, cookies: &str, pool: &sqlx::PgPool) {
    let path = format!("/books/{book}");
    let new_path = format!("/me/books/{book}/chapters/new");
    let form = send(app, request("GET", &new_path, "", cookies, ORIGIN)).await;
    assert_eq!(form.status(), StatusCode::OK);
    let form = body_of(form).await;
    let csrf = csrf_token(&form);
    let command_key = form
        .split("name=\"command_key\" value=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap();
    let payload = format!("number=3&title=PRIVATE-TOC-TITLE&body=PRIVATE-TOC-BODY&is_delayed_publication=1&command_key={command_key}&csrf_token={csrf}");
    let created = send(
        app,
        request(
            "POST",
            &format!("/me/books/{book}/chapters"),
            &payload,
            cookies,
            ORIGIN,
        ),
    )
    .await;
    assert_eq!(created.status(), StatusCode::SEE_OTHER);
    let release = created.headers()[header::LOCATION]
        .to_str()
        .unwrap()
        .to_owned();
    assert!(release.ends_with("/release"));
    let draft = body_of(send(app, request("GET", &path, "", cookies, ORIGIN)).await).await;
    assert!(draft.contains("PRIVATE-TOC-TITLE"));
    assert!(draft.contains("Черновик (не виден читателям)"));
    assert!(!draft.contains("PRIVATE-TOC-BODY"));
    let release_page = send(app, request("GET", &release, "", cookies, ORIGIN)).await;
    assert_eq!(release_page.status(), StatusCode::OK);
    let release_page = body_of(release_page).await;
    fn field<'a>(html: &'a str, name: &str) -> &'a str {
        html.split(&format!("name=\"{name}\" value=\""))
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap()
    }
    let scheduled_utc: String = sqlx::query_scalar(
        "SELECT to_char((clock_timestamp()+interval '1 day') AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI')",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    let payload = format!(
        "expected_revision={}&version_id={}&csrf_token={}&scheduled_utc={scheduled_utc}",
        field(&release_page, "expected_revision"),
        field(&release_page, "version_id"),
        csrf_token(&release_page)
    );
    let schedule_path = release.replace("/release", "/schedule");
    assert_eq!(
        send(app, request("POST", &schedule_path, &payload, cookies, ORIGIN))
            .await
            .status(),
        StatusCode::SEE_OTHER
    );
    let owner = send(app, request("GET", &path, "", cookies, ORIGIN)).await;
    assert_eq!(owner.status(), StatusCode::OK);
    let cache = owner.headers()[header::CACHE_CONTROL].to_str().unwrap();
    assert!(cache.contains("no-store"));
    let html = body_of(owner).await;
    assert!(html.contains("Управление главами"));
    assert!(html.contains(&format!("/me/books/{book}/settings")));
    assert!(html.contains("view=reader#chapters"));
    assert!(html.contains("PRIVATE-TOC-TITLE"));
    assert!(!html.contains("PRIVATE-TOC-BODY"));
    assert!(html.contains(&format!("Отложена до {} UTC", scheduled_utc.replace('T', " "))));
    let public = send(app, request("GET", &path, "", "", ORIGIN)).await;
    assert_eq!(public.status(), StatusCode::OK);
    let html = body_of(public).await;
    assert!(!html.contains("Управление главами"));
    assert!(!html.contains("<!--BOOK_TOC_"));
    assert!(!html.contains("PRIVATE-TOC-TITLE"));
    assert!(!html.contains("PRIVATE-TOC-BODY"));
    let reader = send(
        app,
        request("GET", &format!("{path}?view=reader"), "", cookies, ORIGIN),
    )
    .await;
    assert_eq!(reader.status(), StatusCode::OK);
    let reader = body_of(reader).await;
    assert!(!reader.contains("Показаны все доступные вам главы"));
    assert!(!reader.contains("PRIVATE-TOC-TITLE"));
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
    let forced = body_of(forced).await;
    assert!(!forced.contains("Управление главами"));
    assert!(!forced.contains("PRIVATE-TOC-TITLE"));
}
