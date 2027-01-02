//! STATE-02: actual owner HTTP withdrawal and stale moderator decision.
use super::{call, header, html, pg, StatusCode};
use axum::Router;

pub(super) async fn verify(
    app: &Router,
    url: &str,
    book: i64,
    (owner, reviewer, csrf): (&str, &str, &str),
) {
    let path = format!("/me/books/{book}/settings/delete");
    let start = format!(
        "csrf_token={csrf}&action=start&expected_revision=3&account_password=C08SavedReader2026"
    );
    assert_eq!(
        call(app, "POST", &path, owner, &start).await.status(),
        StatusCode::SEE_OTHER
    );
    let view = html(call(app, "GET", &path, owner, "").await).await;
    assert!(view.contains("value=\"cancel\""));
    let cancel = format!(
        "csrf_token={csrf}&action=cancel&expected_revision=4&account_password=C08SavedReader2026"
    );
    assert_ne!(
        call(app, "POST", &path, reviewer, &cancel).await.status(),
        StatusCode::SEE_OTHER
    );
    let response = call(app, "POST", &path, owner, &cancel).await;
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert_eq!(
        response.headers()[header::LOCATION],
        format!("/books/{book}")
    );
    assert_eq!(
        call(app, "POST", &path, owner, &cancel).await.status(),
        StatusCode::CONFLICT
    );
    let approval = format!("csrf_token={csrf}&request_revision=4&decision=approve&confirmed=yes");
    assert_eq!(
        call(
            app,
            "POST",
            &format!("/moderation/books/{book}/deletion"),
            reviewer,
            &approval,
        )
        .await
        .status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        pg(
            url,
            &format!(
                "SELECT lifecycle_status || ':' || visibility || ':' || lifecycle_revision::text
                 FROM books WHERE id={book}"
            )
        ),
        "in_progress:public:5"
    );
    assert_eq!(
        pg(
            url,
            &format!(
                "SELECT count(*) FROM book_ordinary_deletion_cancellations
                 WHERE book_id={book} AND request_revision=4 AND next_revision=5"
            )
        ),
        "1"
    );
}
