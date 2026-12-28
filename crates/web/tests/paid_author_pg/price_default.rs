//! Shared paid author HTTP fixture; one real Save uses the displayed price default.
use super::*;

pub(super) async fn send(
    app: &Router,
    book: i64,
    session: &str,
    csrf: &str,
    command: &str,
    valid_csrf: bool,
    title: &str,
) -> StatusCode {
    let form = format!(
        "number=1&title={title}&body=Paid%20chapter%20V2&access=paid&price_amount=100&command_key={command}&csrf_token={}",
        if valid_csrf { csrf } else { "wrong-csrf" }
    );
    app.clone()
        .oneshot(
            Request::builder()
                .uri(format!("/me/books/{book}/chapters"))
                .method("POST")
                .header(header::ORIGIN, ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .header(header::COOKIE, cookie(session, csrf))
                .body(Body::from(form))
                .unwrap(),
        )
        .await
        .unwrap()
        .status()
}

pub(super) async fn configure(
    repo: &tor_books::repositories::postgres::PgAuthoring,
    actor: i64,
    session: &str,
    revision: i64,
    price: i64,
) {
    let digest = session_token_digest(session);
    assert_eq!(
        repo.update_author_chapter_price_default(actor, &digest, revision, price)
            .await,
        Ok(revision + 1)
    );
}

pub(super) async fn send_default(
    app: &Router,
    book: i64,
    session: &str,
    csrf: &str,
    command: &str,
) -> StatusCode {
    let form = format!(
        "number=1&title=Paid&body=Paid%20chapter%20V2&access=paid_default&price_pc=0&default_price_amount=100&command_key={command}&csrf_token={csrf}"
    );
    app.clone()
        .oneshot(
            Request::builder()
                .uri(format!("/me/books/{book}/chapters"))
                .method("POST")
                .header(header::ORIGIN, ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .header(header::COOKIE, cookie(session, csrf))
                .body(Body::from(form))
                .unwrap(),
        )
        .await
        .unwrap()
        .status()
}

/// Replay the same save through the native checkbox form, not the legacy selector.
pub(super) async fn send_checkbox(
    app: &Router,
    book: i64,
    session: &str,
    csrf: &str,
    command: &str,
) -> StatusCode {
    let form = format!(
        "number=1&title=Paid&body=Paid%20chapter%20V2&access=paid&paid_price_pc=1&command_key={command}&csrf_token={csrf}"
    );
    app.clone()
        .oneshot(
            Request::builder()
                .uri(format!("/me/books/{book}/chapters"))
                .method("POST")
                .header(header::ORIGIN, ORIGIN)
                .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .header(header::COOKIE, cookie(session, csrf))
                .body(Body::from(form))
                .unwrap(),
        )
        .await
        .unwrap()
        .status()
}
