//! BOOK-04: isolated shared owner TOC acceptance.
use super::*;

/// BOOK-04: real owner metadata on the same book URL, never in the guest
/// TOC, a revoked session, or the owner's explicit reader view.
pub(super) async fn verify_shared_owner_toc(
    app: &Router,
    accounts: &PgAccounts,
    book: i64,
    session: &str,
    revoked: &str,
) {
    use tor_accounts::services::security::generate_session_token;
    use tor_books::{
        repositories::postgres::PgAuthoring,
        services::authoring::{save_chapter, SaveChapterRequest},
    };
    let actor: i64 = fixture_sql(&format!("SELECT owner_user_id FROM books WHERE id={book}"))
        .parse()
        .unwrap();
    let author = PgAuthoring::new(accounts.pool().clone());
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
    let utc = fixture_sql(
        "SELECT to_char((now()+interval '1 day') AT TIME ZONE 'UTC','YYYY-MM-DD\"T\"HH24:MI')",
    );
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

fn fixture_sql(sql: &str) -> String {
    let url = std::env::var("TEST_DATABASE_URL").expect("isolated PostgreSQL test URL");
    assert!(url.starts_with("postgresql://tor_app:") && url.ends_with("/tor_ci"));
    let output = std::process::Command::new("psql")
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
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}
