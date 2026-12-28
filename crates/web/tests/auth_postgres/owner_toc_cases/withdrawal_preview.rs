//! BOOK-07: owner-only native preview is not a withdrawal command.
use super::*;

pub(super) async fn verify_preview(
    app: &Router,
    book: i64,
    session: &str,
    revoked: &str,
    draft: i32,
) {
    let published: i32 = fixture_sql(&format!(
        "SELECT c.chapter_no FROM chapters c JOIN chapter_publications p ON p.chapter_id=c.id
         WHERE c.book_id={book} AND c.visibility='public' AND NOT c.admin_hold AND NOT c.is_deleted
           AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
         ORDER BY c.chapter_no LIMIT 1"
    ))
    .parse()
    .unwrap();
    let route = format!("/me/books/{book}/settings/chapter-order");
    let page = send(app, request("GET", &route, "", session, ORIGIN)).await;
    assert_eq!(page.status(), StatusCode::OK);
    let csrf_cookie = cookie(&page, "tor-dev-csrf=");
    let page = body_of(page).await;
    assert!(page.contains("published-withdrawal-preview"));
    let csrf = csrf_token(&page);
    let form =
        format!("action=published_withdrawal_preview&bulk_numbers={published}&csrf_token={csrf}");
    let cookies = format!("{session}; {csrf_cookie}");
    let no_csrf = send(app, request("POST", &route, &form, session, ORIGIN)).await;
    assert_eq!(no_csrf.status(), StatusCode::FORBIDDEN);
    let revoked = format!("{revoked}; {csrf_cookie}");
    let no_session = send(app, request("POST", &route, &form, &revoked, ORIGIN)).await;
    assert_eq!(no_session.status(), StatusCode::UNAUTHORIZED);
    let ok = send(app, request("POST", &route, &form, &cookies, ORIGIN)).await;
    assert_eq!(ok.status(), StatusCode::OK);
    assert_eq!(ok.headers()[header::CACHE_CONTROL], "no-store");
    let html = body_of(ok).await;
    assert!(html.contains(&format!("Глава №{published}:")));
    assert!(html.contains("Публикация и права чтения не изменились."));
    assert!(!html.contains("published_withdrawal_apply"));
    let mixed = format!(
        "action=published_withdrawal_preview&bulk_numbers={published}%2C{draft}&csrf_token={csrf}"
    );
    let rejected = send(app, request("POST", &route, &mixed, &cookies, ORIGIN)).await;
    assert_eq!(rejected.status(), StatusCode::CONFLICT);
    assert_eq!(rejected.headers()[header::CACHE_CONTROL], "no-store");
    let retry = body_of(rejected).await;
    assert!(!retry.contains(&format!("Глава №{published}:")));
    assert!(retry.contains(&format!(r#"value="{published},{draft}""#)));
    assert!(retry.contains(r#"role="alert""#));
    assert!(!retry.contains("published_withdrawal_apply"));
    let malformed = format!(
        "action=published_withdrawal_preview&bulk_numbers=1%22%3E%3Cbad%3E&csrf_token={csrf}"
    );
    let bad = send(app, request("POST", &route, &malformed, &cookies, ORIGIN)).await;
    assert_eq!(bad.status(), StatusCode::BAD_REQUEST);
    let html = body_of(bad).await;
    assert!(html.contains(r#"value="1&quot;&gt;&lt;bad&gt;""#));
    assert!(!html.contains("<bad>"));
    assert!(!html.contains("bulk_plan"));
    println!("BOOK_07_PUBLISHED_WITHDRAWAL_PREVIEW_HTTP_READ_ONLY_OK");
}
