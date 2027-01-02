//! STATE-02: direct anonymous metadata and inline open-policy reading.
//! The existing rollout fence and pending bodyless S3 denial stay intact.
use super::{body, call, pg, Router, StatusCode};
use axum::http::header;
use tor_reading::repositories::PgReader;

pub(super) async fn verify(
    app: &Router,
    url: &str,
    reader: &PgReader,
    (book, paid, free): (i64, i64, i64),
) {
    let book_path = format!("/books/{book}");
    let paid_path = format!("/reader/{paid}");
    let free_path = format!("/reader/{free}");
    let toc = format!("/api/v1/books/{book}/toc/window?around_chapter_id={free}&limit=2");
    let paths = [&book_path, &paid_path, &free_path, &toc];
    for path in paths {
        let response = call(app, "GET", path, "", "").await;
        assert_eq!(response.status(), StatusCode::OK, "{path}");
        assert_eq!(response.headers()["x-robots-tag"], "noindex, nofollow");
        assert!(response.headers()[header::CACHE_CONTROL]
            .to_str()
            .unwrap()
            .contains("no-store"));
        let html = body(response).await;
        for forbidden in [
            "PRIVATE PAID BODY STATE02",
            "UNRELEASED STATE02 TITLE",
            "property=\"og:title\"",
            "data-free-progress-csrf=",
            "data-free-s3-chapter=",
        ] {
            assert!(!html.contains(forbidden), "{path}: {forbidden}");
        }
        if path == &free_path {
            assert!(html.contains("Exact pending FREE text"));
        } else if path == &paid_path {
            assert!(html.contains("Для чтения нужен доступ"));
        }
    }
    assert!(reader
        .public_chapter_for_session(free as u64, None)
        .await
        .unwrap()
        .is_none());
    assert!(reader
        .pending_guest_chapter_excerpt(free as u64)
        .await
        .unwrap()
        .is_none());
    // Existing policy remains open; changing age or restrictions must deny
    // all four direct anonymous surfaces, not just the full text.
    for update in [
        "access_level='adult'",
        "visibility_status='hidden'",
        "visibility_status='blocked'",
        "admin_hold=TRUE",
    ] {
        pg(url, &format!("UPDATE books SET {update} WHERE id={book}"));
        for path in paths {
            assert_eq!(
                call(app, "GET", path, "", "").await.status(),
                StatusCode::NOT_FOUND,
                "{update}: {path}"
            );
        }
        pg(
            url,
            &format!(
                "UPDATE books SET access_level='basic',visibility_status='active',
                        admin_hold=FALSE WHERE id={book}"
            ),
        );
    }
    assert_eq!(
        pg(
            url,
            &format!(
                "SELECT count(*) FROM reader_saved_free_chapters WHERE chapter_id={free}"
            )
        ),
        "0"
    );
}
