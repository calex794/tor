//! Native, same-origin confirmation on the private purchase list.
use super::*;
use axum::{response::Redirect, Form};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Confirmation {
    csrf_token: String,
    chapter_id: String,
    purchase_id: String,
    previous_version_id: String,
    offered_version_id: String,
}

pub(super) async fn confirm(
    State(state): State<GrantState>,
    headers: HeaderMap,
    Form(form): Form<Confirmation>,
) -> Response {
    if state.reader_s3_origin.is_none() {
        return deny(StatusCode::NOT_FOUND);
    }
    let Some(session) = state.cookies.session_token(&headers) else {
        return deny(StatusCode::UNAUTHORIZED);
    };
    if headers.get(header::ORIGIN).and_then(|v| v.to_str().ok())
        != Some(state.cookies.origin.as_str())
        || !state.cookies.same_origin(&headers)
        || !state.cookies.valid_csrf(&headers, &form.csrf_token)
    {
        return deny(StatusCode::FORBIDDEN);
    }
    let digest = session_token_digest(&session);
    let actor = match state.accounts.active_session_user(&digest).await {
        Ok(Some(id)) => id,
        Ok(None) => return deny(StatusCode::UNAUTHORIZED),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    if !state.rate_limits.lock().await.allow(actor, Instant::now()) {
        return deny(StatusCode::TOO_MANY_REQUESTS);
    }
    let (Ok(actor), Some(purchase), Some(chapter), Some(previous), Some(offered)) = (
        PositiveId::new(actor),
        positive(&form.purchase_id),
        positive(&form.chapter_id),
        positive(&form.previous_version_id),
        positive(&form.offered_version_id),
    ) else {
        return deny(StatusCode::UNPROCESSABLE_ENTITY);
    };
    match state
        .entitlement
        .confirm_edition(actor, &digest, purchase, chapter, previous, offered)
        .await
    {
        Ok(()) => private_response(
            Redirect::to(&format!(
                "/read/paid/{}?purchase_id={}",
                chapter.get(),
                purchase.get()
            )),
            &[],
        ),
        Err(DeliveryError::Conflict) => {
            private_response((StatusCode::CONFLICT, pages::edition_changed()), &[])
        }
        Err(error) => deny(status(error)),
    }
}

/// The only entry point to the paid reader. It never derives a grant from
/// history/progress and shows only purchases still approved by canonical D.
pub(super) async fn purchased_library(
    State(state): State<GrantState>,
    Query(query): Query<PurchaseListQuery>,
    headers: HeaderMap,
) -> Response {
    if state.reader_s3_origin.is_none() {
        return deny(StatusCode::NOT_FOUND);
    }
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
    let Ok(actor) = PositiveId::new(actor) else {
        return deny(StatusCode::SERVICE_UNAVAILABLE);
    };
    let after = match query.after {
        Some(raw) => match positive(&raw) {
            Some(id) => Some(id),
            None => return deny(StatusCode::UNPROCESSABLE_ENTITY),
        },
        None => None,
    };
    let owned = match state.entitlement.readable_purchases(actor, after).await {
        Ok(owned) => owned,
        Err(error) => return deny(status(error)),
    };
    let offers = match state.entitlement.edition_offers(actor, &owned).await {
        Ok(offers) => offers,
        Err(error) => return deny(status(error)),
    };
    let mut response = if offers.is_empty() {
        let mut page = private_response(pages::purchased_chapters_page(&owned), &[]);
        page.headers_mut().insert(
            header::REFERRER_POLICY,
            HeaderValue::from_static("no-referrer"),
        );
        page
    } else {
        // Native POST needs same-origin Referrer-Policy for a non-null Origin.
        let (csrf, cookies) = state.cookies.csrf_for_page(&headers);
        private_response(
            pages::purchases_with_offers(&owned, &offers, &csrf),
            &cookies,
        )
    };
    response
        .headers_mut()
        .insert("x-robots-tag", HeaderValue::from_static("noindex"));
    response
}
