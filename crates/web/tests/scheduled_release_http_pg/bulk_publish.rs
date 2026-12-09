//! BOOK-06: real owner HTML and guest visibility after a group confirmation.
use super::{save_chapter, send, PgAuthoring, Router, SaveChapterRequest, StatusCode, ORIGIN};

fn percent_encode(raw: &str) -> String {
    use std::fmt::Write as _;
    let mut encoded = String::with_capacity(raw.len().saturating_mul(3));
    for byte in raw.bytes() {
        write!(encoded, "%{byte:02X}").expect("writing to String");
    }
    encoded
}

pub(super) async fn verify(
    app: &Router,
    author: &PgAuthoring,
    owner_book: (i64, i64),
    credentials: (&str, &str, &str),
) {
    let (owner, book) = owner_book;
    let (cookie, outsider, csrf) = credentials;
    let path = format!("/me/books/{book}/settings/chapter-order");
    let mut ids = Vec::new();
    for (number, key) in [(7, 'w'), (8, 'x')] {
        let title = format!("Bulk publish chapter {number}");
        let command_key: String = std::iter::repeat_n(key, 43).collect();
        let chapter = save_chapter(SaveChapterRequest {
            book_id: book as u64,
            chapter_id: None,
            number,
            expected_revision: 0,
            title: &title,
            body: "PRIVATE BULK PUBLISH FIXTURE",
            access: "free",
            price_amount: 0,
            command_key: &command_key,
        })
        .unwrap();
        ids.push(
            author
                .create_pending_free_chapter(owner, &chapter)
                .await
                .unwrap()
                .chapter_id,
        );
    }
    let body = format!("action=bulk_publish_preview&bulk_numbers=7-8&csrf_token={csrf}");
    let (status, _) = send(app, "POST", &path, &body, outsider, ORIGIN).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = send(app, "POST", &path, &body, cookie, "http://127.0.0.1:9999").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, html) = send(app, "POST", &path, &body, cookie, ORIGIN).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("Главы: 7, 8."));
    assert!(html.contains("Опубликовать выбранные главы сейчас"));
    assert!(!html.contains("PRIVATE BULK PUBLISH FIXTURE"));
    for chapter in &ids {
        let reader = format!("/reader/{chapter}");
        let (status, _) = send(app, "GET", &reader, "", "", ORIGIN).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
    let plan = html
        .split_once("name=\"bulk_plan\" value=\"")
        .unwrap()
        .1
        .split_once('"')
        .unwrap()
        .0
        .replace("&quot;", "\"");
    let confirm = format!(
        "action=bulk_publish_apply&bulk_plan={}&csrf_token={csrf}",
        percent_encode(&plan)
    );
    let (status, html) = send(app, "POST", &path, &confirm, cookie, ORIGIN).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("Опубликовано глав: 2."));
    let (status, html) = send(app, "POST", &path, &confirm, cookie, ORIGIN).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(html.contains("Группа не опубликована"));
    for chapter in ids {
        let reader = format!("/reader/{chapter}");
        let (status, visible) = send(app, "GET", &reader, "", "", ORIGIN).await;
        assert_eq!(status, StatusCode::OK);
        assert!(visible.contains("PRIVATE BULK PUBLISH FIXTURE"));
    }
}
