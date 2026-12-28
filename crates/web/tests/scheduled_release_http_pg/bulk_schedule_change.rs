//! BOOK-06: round-trip the author HTML for moving and cancelling the same group.
use super::{send, PgAuthoring, Router, StatusCode, ORIGIN};

fn percent_encode(raw: &str) -> String {
    use std::fmt::Write as _;
    let mut encoded = String::with_capacity(raw.len().saturating_mul(3));
    for byte in raw.bytes() {
        write!(encoded, "%{byte:02X}").expect("writing to String");
    }
    encoded
}

fn confirmation(html: &str, csrf: &str) -> String {
    let plan = html
        .split_once("name=\"bulk_plan\" value=\"")
        .unwrap()
        .1
        .split_once('"')
        .unwrap()
        .0
        .replace("&quot;", "\"");
    format!(
        "action=bulk_schedule_change_apply&bulk_plan={}&csrf_token={csrf}",
        percent_encode(&plan)
    )
}

pub(super) async fn verify(
    app: &Router,
    author: &PgAuthoring,
    owner_book: (i64, i64),
    credentials: (&str, &str, &str),
    new_utc: &str,
) {
    let (owner, book) = owner_book;
    let (cookie, outsider, csrf) = credentials;
    let path = format!("/me/books/{book}/settings/chapter-order");
    let move_form = format!(
        "action=bulk_move_preview&bulk_numbers=5-6&bulk_utc={}&csrf_token={csrf}",
        percent_encode(new_utc)
    );
    let (status, _) = send(app, "POST", &path, &move_form, outsider, ORIGIN).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = send(
        app,
        "POST",
        &path,
        &move_form,
        cookie,
        "http://127.0.0.1:9999",
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, html) = send(app, "POST", &path, &move_form, cookie, ORIGIN).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("Подтвердить перенос срока группы"));
    assert!(html.contains("Глава №5"));
    assert!(html.contains("Глава №6"));
    assert!(html.contains("МСК"));
    assert!(!html.contains("PRIVATE BULK SCHEDULE FIXTURE"));
    let move_confirm = confirmation(&html, csrf);
    let (status, html) = send(app, "POST", &path, &move_confirm, cookie, ORIGIN).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("Срок перенесён"));
    let (status, _) = send(app, "POST", &path, &move_confirm, cookie, ORIGIN).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let moved = author
        .preview_bulk_schedule_change(owner, book, &[5, 6], None)
        .await
        .unwrap();
    let cancel_form = format!("action=bulk_cancel_preview&bulk_numbers=5-6&csrf_token={csrf}");
    let (status, html) = send(app, "POST", &path, &cancel_form, cookie, ORIGIN).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("Подтвердить отмену отложки группы"));
    for row in &moved.schedules {
        let saved = author
            .scheduled_free_chapter(owner, book, row.chapter_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            (saved.status.as_str(), saved.scheduled_utc.as_str()),
            ("pending", new_utc)
        );
    }
    let confirm = confirmation(&html, csrf);
    let (status, html) = send(app, "POST", &path, &confirm, cookie, ORIGIN).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("Отложка отменена"));
    let (status, html) = send(app, "POST", &path, &confirm, cookie, ORIGIN).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(html.contains("Расписание группы не изменено"));
    for row in moved.schedules {
        let saved = author
            .scheduled_free_chapter(owner, book, row.chapter_id)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(saved.status, "cancelled");
        let chapter_url = format!("/reader/{}", row.chapter_id);
        let (status, _) = send(app, "GET", &chapter_url, "", "", ORIGIN).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }
}
