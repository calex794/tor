//! BOOK-06: round-trip the real owner HTML preview and single confirmation.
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
    utc: &str,
) {
    let (owner, book) = owner_book;
    let (cookie, outsider, csrf) = credentials;
    let path = format!("/me/books/{book}/settings/chapter-order");
    let mut ids = Vec::new();
    for (number, key) in [(5, 'u'), (6, 'v')] {
        let title = format!("Bulk schedule chapter {number}");
        let command_key: String = std::iter::repeat_n(key, 43).collect();
        let chapter = save_chapter(SaveChapterRequest {
            book_id: book as u64,
            chapter_id: None,
            number,
            expected_revision: 0,
            title: &title,
            body: "PRIVATE BULK SCHEDULE FIXTURE",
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
    let body = format!(
        "action=bulk_schedule_preview&bulk_numbers=5-6&bulk_utc={}&csrf_token={csrf}",
        percent_encode(utc)
    );
    let (status, _) = send(app, "POST", &path, &body, outsider, ORIGIN).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = send(app, "POST", &path, &body, cookie, "http://127.0.0.1:9999").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    for action in [
        "bulk_schedule_preview",
        "bulk_move_preview",
        "bulk_cancel_preview",
        "bulk_publish_preview",
        "bulk_archive_preview",
        "bulk_restore_preview",
        "published_withdrawal_preview",
    ] {
        let mut bad = format!("action={action}&bulk_numbers=6-5&csrf_token={csrf}");
        let has_date = matches!(action, "bulk_schedule_preview" | "bulk_move_preview");
        if has_date {
            bad.push_str("&bulk_utc=");
            bad.push_str(&percent_encode(utc));
        }
        let (status, hidden) = send(app, "POST", &path, &bad, outsider, ORIGIN).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert!(!hidden.contains("bulk_numbers"));
        let (status, retry) = send(app, "POST", &path, &bad, cookie, ORIGIN).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(retry.contains(&format!(r#"name="action" value="{action}""#)));
        assert!(retry.contains(r#"value="6-5" name="bulk_numbers""#));
        assert_eq!(retry.matches(r#"name="bulk_numbers""#).count(), 1);
        assert!(!retry.contains("bulk_plan"));
        if has_date {
            assert!(retry.contains(&format!(r#"value="{utc}""#)));
        }
    }
    let (status, html) = send(app, "POST", &path, &body, cookie, ORIGIN).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("Главы: 5, 6."));
    assert!(html.contains(&format!("Общий срок: {} UTC (", utc.replace('T', " "))));
    assert!(html.contains("МСК)."));
    assert!(!html.contains("PRIVATE BULK SCHEDULE FIXTURE"));
    for chapter in &ids {
        assert!(author
            .scheduled_free_chapter(owner, book, *chapter)
            .await
            .unwrap()
            .is_none());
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
        "action=bulk_schedule_apply&bulk_plan={}&csrf_token={csrf}",
        percent_encode(&plan)
    );
    let (status, html) = send(app, "POST", &path, &confirm, cookie, ORIGIN).await;
    assert_eq!(status, StatusCode::OK);
    assert!(html.contains("В расписание добавлено глав: 2."));
    let (status, html) = send(app, "POST", &path, &confirm, cookie, ORIGIN).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(html.contains("Отложка не назначена"));
    for chapter in ids {
        let row = author
            .scheduled_free_chapter(owner, book, chapter)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.status, "pending");
        assert_eq!(row.scheduled_utc, utc);
    }
}
