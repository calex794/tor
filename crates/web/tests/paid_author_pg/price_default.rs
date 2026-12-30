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

/// Publish through the native checkbox form.
async fn send_checkbox(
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

pub(super) async fn verify_checkbox_and_legacy(
    app: &Router,
    repo: &tor_books::repositories::postgres::PgAuthoring,
    book: i64,
    owner: i64,
    session: &str,
    csrf: &str,
    command: &str,
) {
    assert_eq!(
        send_checkbox(app, book, session, csrf, command).await,
        StatusCode::SEE_OTHER,
        "native paid checkbox must publish a real protected chapter"
    );
    configure(repo, owner, session, 1, 200).await;
    assert_eq!(
        send_default(app, book, session, csrf, command).await,
        StatusCode::SEE_OTHER,
        "old form replay preserves the originally displayed price"
    );
}

/// The read-only router must explain why protected publication is unavailable.
pub(super) async fn verify_read_only_form(app: &Router, book: i64, session: &str, csrf: &str) {
    let (status, page) = browse(
        app,
        &format!("/me/books/{book}/chapters/new"),
        session,
        csrf,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("Платная публикация временно недоступна."));
    assert!(page.contains("id=\"chapter-paid\" type=\"checkbox\" disabled"));
    assert!(!page.contains("name=\"paid_price_pc\""));
}

/// The writer exposes a native checkbox and the exact displayed default price.
pub(super) async fn verify_paid_form(app: &Router, book: i64, session: &str, csrf: &str) {
    let (status, page) = browse(
        app,
        &format!("/me/books/{book}/chapters/new"),
        session,
        csrf,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("type=\"checkbox\" name=\"access\" value=\"paid\""));
    assert!(page.contains("data-chapter-price value=\"1\""));
}
