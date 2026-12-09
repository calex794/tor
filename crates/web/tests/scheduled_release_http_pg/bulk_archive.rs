//! BOOK-07: owner review, reversible archive, and a single-draft recovery.
use super::{send, PgAuthoring, Router, StatusCode, ORIGIN};
use tor_books::repositories::postgres::BulkDraftArchiveAction::Archive;

fn confirmation(html: &str, csrf: &str) -> String {
    let plan = html
        .split_once("name=\"bulk_plan\" value=\"")
        .unwrap()
        .1
        .split_once('"')
        .unwrap()
        .0
        .replace("&quot;", "\"");
    use std::fmt::Write as _;
    let mut encoded = String::with_capacity(plan.len().saturating_mul(3));
    for byte in plan.bytes() {
        write!(encoded, "%{byte:02X}").expect("writing to String");
    }
    format!("action=bulk_archive_apply&bulk_plan={encoded}&csrf_token={csrf}")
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
    let original = author
        .preview_bulk_draft_archive(owner, book, &[5, 6], Archive)
        .await
        .unwrap();
    let choose = format!("action=bulk_archive_preview&bulk_numbers=5-6&csrf_token={csrf}");
    let (status, _) = send(app, "POST", &path, &choose, outsider, ORIGIN).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, html) = send(app, "POST", &path, &choose, cookie, ORIGIN).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("Подтвердить отправку в архив"));
    assert!(html.contains("Главы: 5, 6."));
    assert!(!html.contains("PRIVATE BULK SCHEDULE FIXTURE"));
    let apply = confirmation(&html, csrf);
    let (status, html) = send(app, "POST", &path, &apply, cookie, ORIGIN).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("Черновики в архиве"));
    let list_page = format!("{path}?archive_after=0");
    let (status, html) = send(app, "GET", &list_page, "", cookie, ORIGIN).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("Глава №5: Bulk schedule chapter 5"));
    assert!(html.contains("Глава №6: Bulk schedule chapter 6"));
    assert!(html.contains("name=\"restore_chapter\" value=\"5\""));
    assert!(html.contains("name=\"restore_chapter\" value=\"6\""));
    let selected_page = format!("{path}?archive_after=0&restore_chapter=6&restore_chapter=5");
    let (status, html) = send(app, "GET", &selected_page, "", cookie, ORIGIN).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("id=\"restore-numbers\" class=\"ui-input\" value=\"5, 6\""));
    assert!(html.contains("id=\"archive-numbers\" class=\"ui-input\" value=\"\""));
    assert_eq!(
        author
            .list_archived_author_drafts(owner, book, 0)
            .await
            .unwrap()
            .len(),
        2
    );
    let (status, _) = send(app, "GET", &selected_page, "", outsider, ORIGIN).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = send(app, "GET", &list_page, "", outsider, ORIGIN).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = send(app, "POST", &path, &apply, cookie, ORIGIN).await;
    assert_eq!(status, StatusCode::CONFLICT);
    for row in &original.chapters {
        assert!(author
            .pending_free_chapter(owner, book, row.chapter_id)
            .await
            .unwrap()
            .is_none());
    }
    let choose = format!("action=bulk_restore_preview&bulk_numbers=5%2C6&csrf_token={csrf}");
    let (status, html) = send(app, "POST", &path, &choose, cookie, ORIGIN).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("Главы: 5, 6."));
    let restore = confirmation(&html, csrf);
    let (status, html) = send(app, "POST", &path, &restore, cookie, ORIGIN).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("Черновики восстановлены"));
    assert_eq!(
        send(app, "POST", &path, &restore, cookie, ORIGIN).await.0,
        StatusCode::CONFLICT
    );
    for row in original.chapters {
        let restored = author
            .pending_free_chapter(owner, book, row.chapter_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(restored.version_id, row.version_id);
        let reader = format!("/reader/{}", row.chapter_id);
        assert_eq!(
            send(app, "GET", &reader, "", "", ORIGIN).await.0,
            StatusCode::NOT_FOUND
        );
    }
    assert!(author
        .list_archived_author_drafts(owner, book, 0)
        .await
        .unwrap()
        .is_empty());
}
