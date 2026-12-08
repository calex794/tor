//! Explicit opt-in same-origin raster source. No production reader activation.
use super::free_response;
use crate::auth_cookies::{private_response, CookiePolicy};
use axum::{
    extract::{Path, Query, State},
    http::{header, HeaderMap, HeaderValue, Method, StatusCode},
    response::Response,
    routing::get,
    Router,
};
use serde::Deserialize;
use std::{sync::Arc, time::Duration};
use tokio::sync::Semaphore;
use tor_accounts::{repositories::PgAccounts, services::security::session_token_digest};
use tor_books::repositories::paid_assets::PgPaidAssets;
use tor_contracts::paid_delivery::{
    ChapterVersionRef, DeliveryError, ObjectId, PositiveId, VerifiedAssetSourcePort,
};
use tor_reading::{
    repositories::free_s3_ref::PgFreeS3Ref,
    services::paid_delivery::{read_free_edition_asset_source, FreeAssetAccess},
};

#[derive(Clone)]
struct AssetState {
    accounts: PgAccounts,
    cookies: CookiePolicy,
    authority: PgFreeS3Ref,
    assets: PgPaidAssets,
    source: Arc<dyn VerifiedAssetSourcePort>,
    slots: Arc<Semaphore>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Lookup {
    version_id: i64,
    mode: Option<String>,
}

pub fn router(
    accounts: PgAccounts,
    secure: bool,
    public_origin: String,
    source: Arc<dyn VerifiedAssetSourcePort>,
) -> Router {
    let pool = accounts.pool().clone();
    let state = AssetState {
        accounts,
        cookies: CookiePolicy {
            secure,
            origin: public_origin,
        },
        authority: PgFreeS3Ref::new(pool.clone()),
        assets: PgPaidAssets::new(pool),
        source,
        slots: Arc::new(Semaphore::new(4)),
    };
    Router::new()
        .route("/api/v1/chapters/{id}/free-assets/{asset}", get(image))
        .with_state(state)
}

fn deny(status: StatusCode) -> Response {
    free_response(private_response(status, &[]))
}

async fn image(
    State(state): State<AssetState>,
    Path((chapter, asset)): Path<(i64, String)>,
    Query(query): Query<Lookup>,
    headers: HeaderMap,
    method: Method,
) -> Response {
    if method != Method::GET
        || !state.cookies.same_origin(&headers)
        || headers.contains_key(header::RANGE)
        || headers.contains_key(header::IF_RANGE)
        || crate::public_reader_http::is_speculative_navigation(&headers)
        || headers
            .get("sec-fetch-site")
            .is_some_and(|site| !matches!(site.to_str(), Ok("same-origin" | "none")))
    {
        return deny(StatusCode::FORBIDDEN);
    }
    let (Ok(chapter_id), Ok(version_id), Ok(asset_id)) = (
        PositiveId::new(chapter),
        PositiveId::new(query.version_id),
        ObjectId::parse(&asset),
    ) else {
        return deny(StatusCode::NOT_FOUND);
    };
    let pinned = ChapterVersionRef {
        chapter_id,
        version_id,
    };
    let digest = state
        .cookies
        .session_token(&headers)
        .map(|session| session_token_digest(&session));
    let access = match query.mode.as_deref() {
        None => FreeAssetAccess::Current(digest.as_ref()),
        Some("saved") => match digest.as_ref() {
            Some(digest) => FreeAssetAccess::Saved(digest),
            None => return deny(StatusCode::UNAUTHORIZED),
        },
        _ => return deny(StatusCode::BAD_REQUEST),
    };
    let actor = match digest.as_ref() {
        Some(digest) => match state.accounts.active_session_user(digest).await {
            Ok(Some(actor)) => Some(actor),
            Ok(None) => return deny(StatusCode::UNAUTHORIZED),
            Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
        },
        None => None,
    };
    let Ok(_slot) = state.slots.try_acquire() else {
        return deny(StatusCode::TOO_MANY_REQUESTS);
    };
    let source = match tokio::time::timeout(
        Duration::from_secs(10),
        read_free_edition_asset_source(
            &state.authority,
            &state.assets,
            state.source.as_ref(),
            pinned,
            &asset_id,
            access,
        ),
    )
    .await
    {
        Ok(Ok(source)) => source,
        Ok(Err(DeliveryError::Hidden | DeliveryError::Denied)) => {
            return deny(StatusCode::NOT_FOUND)
        }
        Ok(Err(DeliveryError::Conflict)) => return deny(StatusCode::CONFLICT),
        _ => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    if let Some(digest) = digest.as_ref() {
        match state.accounts.active_session_user(digest).await {
            Ok(current) if current == actor => {}
            Ok(_) => return deny(StatusCode::UNAUTHORIZED),
            Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
        }
    }
    let mut response = free_response(private_response(
        ([(header::CONTENT_TYPE, source.mime)], source.bytes),
        &[],
    ));
    response.headers_mut().insert(
        "cross-origin-resource-policy",
        HeaderValue::from_static("same-origin"),
    );
    response
}
