//! D-05/H: GET shell for an authorized Layer CURRENT chapter.
//! The POST grant independently re-checks the same Layer entitlement.
use super::*;

pub(super) async fn layer_reader(
    State(state): State<GrantState>,
    Path(raw_chapter): Path<String>,
    headers: HeaderMap,
    source: Option<axum::Extension<paid_source::PaidVerifiedSource>>,
    assets: Option<axum::Extension<paid_source::asset::PaidVerifiedAssetSource>>,
) -> Response {
    if !state.layer_reader_enabled {
        return deny(StatusCode::NOT_FOUND);
    }
    let Some(s3_origin) = state.reader_s3_origin.as_deref() else {
        return deny(StatusCode::NOT_FOUND);
    };
    let Some(session) = state.cookies.session_token(&headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    let actor = match state
        .accounts
        .active_session_user(&session_token_digest(&session))
        .await
    {
        Ok(Some(actor)) => actor,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let (Some(chapter_id), Ok(actor_id)) = (positive(&raw_chapter), PositiveId::new(actor)) else {
        return deny(StatusCode::NOT_FOUND);
    };

    // The metadata query repeats the concrete D entitlement check and fails
    // closed for expired subscriptions, age gates and site moderation.
    let (anchor, display_revision) = match state
        .layer
        .toc_anchor_with_revision(actor_id, chapter_id)
        .await
    {
        Ok(anchor) => anchor,
        Err(error) => return deny(status(error)),
    };

    // No chapter text, S3 object path, DEK or signed GET in the HTML document.
    // The browser POST has independent session, Origin, CSRF and rate limits.
    let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
    // A non-authorizing, chapter-specific namespace for the tab cursor.
    // Never expose the session, its database lookup digest or the actor id.
    let scope = hex::encode(session_token_digest(&format!(
        "tor-layer-tab-v1:{raw_chapter}:{session}"
    )));
    let shell = crate::layer_reader_pages::layer_reader_shell(
        &anchor,
        &csrf,
        s3_origin,
        display_revision,
        &scope,
    );
    let shell = crate::author_chapter_http::reader_link::decorate(
        tor_books::repositories::postgres::PgAuthoring::new(state.accounts.pool().clone()),
        actor,
        (anchor.book_id, anchor.chapter_id),
        shell,
    )
    .await;
    let shell = match paid_source::mark_shell(shell, source.is_some(), None) {
        Ok(shell) => shell,
        Err(status) => return deny(status),
    };
    let mut response = private_response(shell, &cookies);
    let image_sources = if source.is_some() && assets.is_some() {
        "'self' blob:"
    } else {
        "'self'"
    };
    let csp = format!(
        "default-src 'none'; script-src 'self'; style-src 'self'; img-src {image_sources}; \
         connect-src 'self' {s3_origin}; form-action 'self'; base-uri 'none'; frame-ancestors 'none'"
    );
    let Ok(value) = HeaderValue::from_str(&csp) else {
        return deny(StatusCode::SERVICE_UNAVAILABLE);
    };
    response
        .headers_mut()
        .insert("content-security-policy", value);
    response.headers_mut().insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    response
        .headers_mut()
        .insert("x-robots-tag", HeaderValue::from_static("noindex"));
    crate::recommendation_http::visits::book_response(response, anchor.book_id, 1)
}
