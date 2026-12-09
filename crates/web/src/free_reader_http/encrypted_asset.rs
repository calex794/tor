//! Explicit opt-in same-origin raster delivery for exact encrypted FREE editions.
//! Not mounted by normal startup; body renderer acceptance is separate.
use super::free_response;
use crate::auth_cookies::{private_response, CookiePolicy};
use axum::{
    extract::{Path, Query, State},
    http::{header, HeaderMap, HeaderValue, Method, StatusCode},
    response::{IntoResponse, Response},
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
    references: PgFreeS3Ref,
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
        references: PgFreeS3Ref::new(pool.clone()),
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
    query: Result<Query<Lookup>, axum::extract::rejection::QueryRejection>,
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
    let Ok(Query(query)) = query else {
        return deny(StatusCode::BAD_REQUEST);
    };
    let (Ok(chapter_id), Ok(version_id), Ok(asset_id)) = (
        PositiveId::new(chapter),
        PositiveId::new(query.version_id),
        ObjectId::parse(&asset),
    ) else {
        return deny(StatusCode::BAD_REQUEST);
    };
    let digest = state
        .cookies
        .session_token(&headers)
        .map(|session| session_token_digest(&session));
    let access = match query.mode.as_deref() {
        None => FreeAssetAccess::Current(digest.as_ref()),
        Some("saved") => match digest.as_ref() {
            Some(digest) => FreeAssetAccess::Saved(digest),
            None => return deny(StatusCode::NOT_FOUND),
        },
        _ => return deny(StatusCode::BAD_REQUEST),
    };
    let Ok(_slot) = state.slots.try_acquire() else {
        return deny(StatusCode::TOO_MANY_REQUESTS);
    };
    let result = tokio::time::timeout(Duration::from_secs(10), async {
        let actor = match digest.as_ref() {
            Some(digest) => match state.accounts.active_session_user(digest).await {
                Ok(Some(actor)) => Some(actor),
                Ok(None) => return Err(DeliveryError::Denied),
                Err(_) => return Err(DeliveryError::Unavailable),
            },
            None => None,
        };
        let image = read_free_edition_asset_source(
            &state.references,
            &state.assets,
            state.source.as_ref(),
            ChapterVersionRef {
                chapter_id,
                version_id,
            },
            &asset_id,
            access,
        )
        .await?;
        // Never deliver a private response after the presented session has
        // ceased to identify the original actor, even for an open edition.
        if let Some(digest) = digest.as_ref() {
            match state.accounts.active_session_user(digest).await {
                Ok(current) if current == actor => {}
                Ok(_) => return Err(DeliveryError::Denied),
                Err(_) => return Err(DeliveryError::Unavailable),
            }
        }
        Ok(image)
    })
    .await;
    let image = match result {
        Ok(Ok(image)) => image,
        Ok(Err(DeliveryError::Hidden | DeliveryError::Denied)) => {
            return deny(StatusCode::NOT_FOUND);
        }
        Ok(Err(DeliveryError::Conflict)) => return deny(StatusCode::CONFLICT),
        _ => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let mut response = ([(header::CONTENT_TYPE, image.media_type)], image.bytes).into_response();
    response.headers_mut().insert(
        "cross-origin-resource-policy",
        HeaderValue::from_static("same-origin"),
    );
    free_response(private_response(response, &[]))
}
