//! STATE-02 canonical direct Book page for a verified pending request.
use super::{auth_cookies, pages, reading_status, AppState, TocQuery};
use axum::{
    http::{header, HeaderMap, HeaderValue, StatusCode, Uri},
    response::Response,
};

pub(super) async fn response(
    state: &AppState,
    headers: &HeaderMap,
    id: u64,
    uri: &Uri,
    query: &TocQuery,
    digest: Option<&[u8; 32]>,
) -> Option<Response> {
    let digest = digest?;
    let reader = state.reader.as_ref()?;
    let limit = query.limit.unwrap_or(100);
    let (book, presentation) = match reader
        .pending_book_page_for_session(id, limit, query.after.as_deref(), Some(digest))
        .await
    {
        Ok(Some(page)) => page,
        Ok(None) => return None,
        Err(error) => return Some(auth_cookies::private_response(reading_status(error), &[])),
    };
    let html = pages::pending_book::render(&book, limit, state.paid_batch_browser_enabled);
    let html = pages::book_detail_presentation::attach(
        html,
        &presentation,
        &book.genres,
        state.follow_control.as_ref(),
    )
    .await;
    let (html, _) =
        crate::book_detail_toc::attach(state, headers, &book, &presentation, html).await;
    let html = crate::book_detail_shell::decorate(html, uri);
    let html = crate::cover_http::book_appearance_from_cookie(html, headers, true);
    // The initial gate is not reusable after asynchronous decoration.
    match reader
        .pending_book_page_for_session(id, limit, query.after.as_deref(), Some(digest))
        .await
    {
        Ok(Some((current, metadata))) if current == book && metadata == presentation => {}
        Ok(_) => return Some(auth_cookies::private_response(StatusCode::NOT_FOUND, &[])),
        Err(error) => return Some(auth_cookies::private_response(reading_status(error), &[])),
    }
    let mut response = auth_cookies::private_response(html, &[]);
    response.headers_mut().insert(
        "x-robots-tag",
        HeaderValue::from_static("noindex, nofollow"),
    );
    response
        .headers_mut()
        .insert(header::VARY, HeaderValue::from_static("Cookie"));
    Some(response)
}
