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

    let canonical = book_path.strip_prefix("/me").expect("owner book path");
    let private = send(app, request("GET", canonical, "", author_cookies, ORIGIN)).await;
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

/// BOOK-01: use the existing isolated PG fixture only after its reader and
/// account assertions. No HTTP write or S3 fallback is enabled by this test.
pub(super) async fn verify_public_import_append(app: &Router, accounts: &PgAccounts, book: i64) {
    use tor_accounts::services::security::generate_session_token;
    use tor_books::{
        repositories::postgres::PgAuthoring,
        services::{authoring::AuthorError, chapter_file_import::ImportedChapter},
    };

    let owner: i64 = fixture_sql(&format!("SELECT owner_user_id FROM books WHERE id={book}"))
        .parse()
        .unwrap();
    let authoring = PgAuthoring::new(accounts.pool().clone());
    let last = authoring
        .next_owned_chapter_number(owner, book)
        .await
        .unwrap()
        - 1;
    let old = fixture_sql(&format!(
        "SELECT coalesce(json_agg(json_build_array(id,chapter_no,title) ORDER BY id),'[]')
         FROM chapters WHERE book_id={book}"
    ));
    let batch = vec![
        ImportedChapter {
            number: last + 1,
            title: "BOOK-01 hidden append A".into(),
            body: "BOOK-01 PRIVATE A".into(),
        },
        ImportedChapter {
            number: last + 3,
            title: "BOOK-01 hidden append B".into(),
            body: "BOOK-01 PRIVATE B".into(),
        },
    ];
    let key = generate_session_token();
    let other_key = generate_session_token();
    assert!(matches!(
        authoring
            .append_public_chapter_batch(-1, book, &key, &batch)
            .await,
        Err(AuthorError::Invalid)
    ));
    assert!(matches!(
        authoring
            .append_public_chapter_batch(owner + 1, book, &key, &batch)
            .await,
        Err(AuthorError::Missing)
    ));
    let mut invalid = batch.clone();
    invalid[1].number = last;
    assert!(matches!(
        authoring
            .append_public_chapter_batch(owner, book, &key, &invalid)
            .await,
        Err(AuthorError::Conflict)
    ));
    let (a, b) = tokio::join!(
        authoring.append_public_chapter_batch(owner, book, &key, &batch),
        authoring.append_public_chapter_batch(owner, book, &other_key, &batch),
    );
    let winner = match (a, b) {
        (Ok(2), Err(AuthorError::Conflict)) => &key,
        (Err(AuthorError::Conflict), Ok(2)) => &other_key,
        _ => panic!("exactly one concurrent append must succeed"),
    };
    assert_eq!(
        authoring
            .append_public_chapter_batch(owner, book, winner, &batch)
            .await
            .unwrap(),
        2
    );
    assert!(matches!(
        authoring
            .import_draft_chapter_batch(owner, book, winner, &batch)
            .await,
        Err(AuthorError::Conflict)
    ));
    let mut altered = batch.clone();
    altered[0].body.push('!');
    assert!(matches!(
        authoring
            .append_public_chapter_batch(owner, book, winner, &altered)
            .await,
        Err(AuthorError::Conflict)
    ));
    let unchanged = fixture_sql(&format!(
        "SELECT coalesce(json_agg(json_build_array(id,chapter_no,title) ORDER BY id),'[]')
         FROM chapters WHERE book_id={book} AND chapter_no<={last}"
    ));
    assert_eq!(old, unchanged);
    let new_rows: Vec<(i64, i32, String, bool, bool, bool)> =
        serde_json::from_str(&fixture_sql(&format!(
            "SELECT coalesce(json_agg(json_build_array(c.id,c.chapter_no,c.visibility,
                EXISTS(SELECT 1 FROM chapter_working_drafts d WHERE d.chapter_id=c.id),
                EXISTS(SELECT 1 FROM chapter_publications p WHERE p.chapter_id=c.id),
                EXISTS(SELECT 1 FROM chapter_first_release_events e WHERE e.chapter_id=c.id))
                ORDER BY c.chapter_no),'[]')
             FROM chapters c WHERE c.book_id={book} AND c.chapter_no>{last}"
        )))
        .unwrap();
    assert_eq!(new_rows.len(), 2);
    for (row, input) in new_rows.iter().zip(&batch) {
        assert_eq!(row.1, input.number);
        assert_eq!(row.2, "draft");
        assert!(row.3);
        assert!(!row.4);
        assert!(!row.5);
        let response = send(
            app,
            request("GET", &format!("/reader/{}", row.0), "", "", ORIGIN),
        )
        .await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }
    let public = send(
        app,
        request("GET", &format!("/books/{book}"), "", "", ORIGIN),
    )
    .await;
    assert_eq!(public.status(), StatusCode::OK);
    let html = body_of(public).await;
    assert!(!html.contains("BOOK-01 hidden append"));
    assert!(!html.contains("BOOK-01 PRIVATE"));
}

// Same disposable test guard and psql path as B-04. The web crate does not
// depend directly on SQLx; read-only evidence must not add that dependency.
pub(super) fn fixture_sql(sql: &str) -> String {
    let url = std::env::var("TEST_DATABASE_URL").expect("isolated PostgreSQL test URL");
    assert!(url.starts_with("postgresql://tor_app:") && url.ends_with("/tor_ci"));
    let result = std::process::Command::new("psql")
        .args([
            "-X",
            "-A",
            "-t",
            "-q",
            "-v",
            "ON_ERROR_STOP=1",
            "--dbname",
            &url,
            "--command",
            sql,
        ])
        .output()
        .expect("psql installed on disposable CI");
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).unwrap().trim().to_owned()
}
