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

/// BOOK-04: real owner metadata on the same book URL, never in the guest
/// TOC, a revoked session, or the owner's explicit reader view.
pub(super) async fn verify_shared_owner_toc(
    app: &Router,
    pool: &sqlx::PgPool,
    book: i64,
    session: &str,
    revoked: &str,
) {
    use tor_accounts::services::security::generate_session_token;
    use tor_books::{
        repositories::postgres::PgAuthoring,
        services::authoring::{save_chapter, SaveChapterRequest},
    };
    let actor: i64 = sqlx::query_scalar("SELECT owner_user_id FROM books WHERE id=$1")
        .bind(book)
        .fetch_one(pool)
        .await
        .unwrap();
    let author = PgAuthoring::new(pool.clone());
    let start = author.next_owned_chapter_number(actor, book).await.unwrap();
    let mut saved = Vec::new();
    for (number, title) in [
        (start, "OWNER_TOC_DRAFT"),
        (start + 1, "OWNER_TOC_SCHEDULE"),
    ] {
        let command = save_chapter(SaveChapterRequest {
            book_id: book as u64,
            chapter_id: None,
            number,
            expected_revision: 0,
            title,
            body: "OWNER_TOC_PRIVATE_BODY",
            access: "free",
            price_amount: 0,
            command_key: &generate_session_token(),
        })
        .unwrap();
        saved.push(
            author
                .create_pending_free_chapter(actor, &command)
                .await
                .unwrap(),
        );
    }
    let utc: String = sqlx::query_scalar(
        "SELECT to_char((now()+interval '1 day') AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI')",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    author
        .schedule_pending_free_chapter(
            actor,
            book,
            saved[1].chapter_id,
            saved[1].revision,
            saved[1].version_id,
            &utc,
        )
        .await
        .unwrap();
    let path = format!("/books/{book}");
    for cookies in ["", revoked] {
        let response = send(app, request("GET", &path, "", cookies, ORIGIN)).await;
        assert_eq!(response.status(), StatusCode::OK);
        let html = body_of(response).await;
        assert!(!html.contains("OWNER_TOC_"));
        assert!(!html.contains("Управление главами"));
        assert!(!html.contains("<!--BOOK_TOC_ITEMS_"));
    }
    let response = send(app, request("GET", &path, "", session, ORIGIN)).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let html = body_of(response).await;
    assert!(html.contains("OWNER_TOC_DRAFT"));
    assert!(html.contains("OWNER_TOC_SCHEDULE"));
    assert!(html.contains("Черновик (не виден читателям)"));
    assert!(html.contains("Отложена:"));
    assert!(html.contains("Управлять отложкой"));
    assert!(html.contains(&format!(
        "/me/books/{book}/chapters/{}/edit",
        saved[0].chapter_id
    )));
    assert!(html.contains(&format!("/me/books/{book}/settings")));
    assert!(!html.contains("OWNER_TOC_PRIVATE_BODY"));
    for chapter in &saved {
        assert!(!html.contains(&format!("href=\"/reader/{}\"", chapter.chapter_id)));
    }
    let preview = send(
        app,
        request("GET", &format!("{path}?view=reader"), "", session, ORIGIN),
    )
    .await;
    assert_eq!(preview.status(), StatusCode::OK);
    let preview = body_of(preview).await;
    assert!(!preview.contains("OWNER_TOC_"));
    assert!(!preview.contains("Управлять отложкой"));
    assert!(preview.contains("Вернуться к управлению главами"));
    let next = format!("{path}?limit=1&after={}.{}", start, saved[0].chapter_id);
    let next = send(app, request("GET", &next, "", session, ORIGIN)).await;
    assert_eq!(next.status(), StatusCode::OK);
    let next = body_of(next).await;
    assert!(!next.contains("OWNER_TOC_DRAFT"));
    assert!(next.contains("OWNER_TOC_SCHEDULE"));
}
