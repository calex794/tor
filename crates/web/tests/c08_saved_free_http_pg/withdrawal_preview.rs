//! BOOK-07: the real historical FREE pin is visible to preview, never mutated.
use super::{call, header, html, StatusCode};
use axum::Router;

pub(super) async fn verify(
    app: &Router,
    (book, chapter): (i64, i64),
    (owner, outsider, csrf): (&str, &str, &str),
) {
    let path = format!("/me/books/{book}/settings/chapter-order");
    let form = format!("action=published_withdrawal_preview&bulk_numbers=1&csrf_token={csrf}");
    let response = call(app, "POST", &path, owner, &form).await;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let body = html(response).await;
    assert!(body.contains("есть сохранённая бесплатная редакция"));
    assert!(body.contains("Публикация и права чтения не изменились."));
    assert!(!body.contains("Pinned ORIGINAL V1"));
    assert!(!body.contains("Current V2"));
    assert!(!body.contains("published_withdrawal_apply"));

    let denied = call(app, "POST", &path, outsider, &form).await;
    assert_eq!(denied.status(), StatusCode::NOT_FOUND);
    assert!(!html(denied)
        .await
        .contains("есть сохранённая бесплатная редакция"));

    let canonical = call(app, "GET", &format!("/reader/{chapter}"), "", "").await;
    assert_eq!(canonical.status(), StatusCode::OK);
    assert!(html(canonical).await.contains("Current V2"));
    let saved = call(
        app,
        "GET",
        &format!("/me/library/saved/{chapter}"),
        owner,
        "",
    )
    .await;
    assert_eq!(saved.status(), StatusCode::OK);
    let bytes = html(saved).await;
    assert!(bytes.contains("<span id=\"saved-resume\"></span>"));
    assert!(bytes
        .replace("<span id=\"saved-resume\"></span>", "")
        .contains("Pinned ORIGINAL V1"));
    assert!(!bytes.contains("Current V2"));
    println!("BOOK_07_PREVIEW_PRESERVES_REAL_SAVED_FREE_V1_AND_PUBLIC_V2_OK");
}
