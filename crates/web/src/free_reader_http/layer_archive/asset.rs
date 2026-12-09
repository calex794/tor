//! DROP-U1t: opt-in, exact archived Layer image. No provider capability,
//! public/saved FREE fallback or browser-selected entitlement.
use super::{actor, csrf_valid, deny, FreeGrantState};
use axum::{
    extract::{Path, State},
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Extension, Router,
};
use std::{sync::Arc, time::Duration};
use tokio::sync::Semaphore;
use tor_books::repositories::paid_assets::PgPaidAssets;
use tor_contracts::paid_delivery::{
    ChapterVersionRef, ContentCodec, DeliveryError, EncryptedObjectKind, EncryptedObjectRef,
    FreeEditionAssetPort, ObjectId, PositiveId, VerifiedAssetSource, VerifiedAssetSourcePort,
};

#[derive(Clone)]
pub(in super::super) struct LayerAssetSource {
    storage: Arc<dyn VerifiedAssetSourcePort>,
    slots: Arc<Semaphore>,
}

/// Explicit assembly only. The archive router must separately be enabled.
/// Ordinary startup does not attach this extension.
pub fn with_encrypted_layer_asset_source(
    app: Router,
    storage: Arc<dyn VerifiedAssetSourcePort>,
) -> Router {
    app.layer(Extension(LayerAssetSource {
        storage,
        slots: Arc::new(Semaphore::new(4)),
    }))
}

fn status(error: DeliveryError) -> StatusCode {
    match error {
        DeliveryError::Hidden | DeliveryError::Denied => StatusCode::NOT_FOUND,
        DeliveryError::Conflict => StatusCode::CONFLICT,
        _ => StatusCode::SERVICE_UNAVAILABLE,
    }
}

type Edition = (ChapterVersionRef, EncryptedObjectRef, [u8; 32]);

async fn resolve(
    state: &FreeGrantState,
    viewer: PositiveId,
    expected: ChapterVersionRef,
) -> Result<Edition, StatusCode> {
    let version = state
        .layer
        .archived_free_version(viewer, expected.chapter_id)
        .await
        .map_err(status)?
        .ok_or(StatusCode::NOT_FOUND)?;
    if version != expected.version_id {
        return Err(StatusCode::NOT_FOUND);
    }
    state
        .references
        .archived_encrypted_free_with_assets(expected)
        .await
        .map_err(status)?
        .ok_or(StatusCode::NOT_FOUND)
}

async fn read(
    state: &FreeGrantState,
    source: &LayerAssetSource,
    viewer: PositiveId,
    expected: ChapterVersionRef,
    asset: &ObjectId,
) -> Result<VerifiedAssetSource, StatusCode> {
    let edition = resolve(state, viewer, expected).await?;
    let body = &edition.1.object.object_id;
    let assets = PgPaidAssets::new(state.accounts.pool().clone());
    let encrypted = assets
        .encrypted_free_edition_asset(expected, body, asset)
        .await
        .map_err(status)?
        .ok_or(StatusCode::NOT_FOUND)?;
    if encrypted.object.object_id != *asset
        || encrypted.object.kind != EncryptedObjectKind::ChapterAsset
        || encrypted.codec != ContentCodec::None
        || encrypted.wrapped_key_id.is_empty()
        || encrypted.aad.is_empty()
        || !(32..=8 * 1024 * 1024 + 16).contains(&encrypted.object.size_bytes)
    {
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    }
    let image = source
        .storage
        .read_verified_free_edition_asset(expected, body, &encrypted)
        .await
        .map_err(status)?;
    if !(16..=8 * 1024 * 1024).contains(&image.bytes.len())
        || image.bytes.len() as u64 + 16 != encrypted.object.size_bytes
        || !matches!(image.media_type, "image/png" | "image/jpeg" | "image/webp")
    {
        return Err(StatusCode::SERVICE_UNAVAILABLE);
    }
    if assets
        .encrypted_free_edition_asset(expected, body, asset)
        .await
        .map_err(status)?
        .as_ref()
        != Some(&encrypted)
        || resolve(state, viewer, expected).await? != edition
    {
        return Err(StatusCode::CONFLICT);
    }
    Ok(image)
}

pub(in super::super) async fn image(
    State(state): State<FreeGrantState>,
    Path((chapter, version, raw_asset)): Path<(i64, i64, String)>,
    headers: HeaderMap,
    source: Option<Extension<LayerAssetSource>>,
) -> Response {
    let Some(Extension(source)) = source else {
        return deny(StatusCode::NOT_FOUND);
    };
    if !csrf_valid(&state.cookies, &headers)
        || crate::public_reader_http::is_speculative_navigation(&headers)
    {
        return deny(StatusCode::FORBIDDEN);
    }
    if headers.contains_key(header::RANGE) || headers.contains_key(header::IF_RANGE) {
        return deny(StatusCode::BAD_REQUEST);
    }
    let (Ok(chapter_id), Ok(version_id), Ok(asset)) = (
        PositiveId::new(chapter),
        PositiveId::new(version),
        ObjectId::parse(&raw_asset),
    ) else {
        return deny(StatusCode::NOT_FOUND);
    };
    let Ok(_slot) = source.slots.try_acquire() else {
        return deny(StatusCode::TOO_MANY_REQUESTS);
    };
    let result = tokio::time::timeout(Duration::from_secs(10), async {
        let viewer = actor(&state, &headers).await?;
        let expected = ChapterVersionRef {
            chapter_id,
            version_id,
        };
        let image = read(&state, &source, viewer, expected, &asset).await?;
        if actor(&state, &headers).await? != viewer {
            return Err(StatusCode::NOT_FOUND);
        }
        Ok(image)
    })
    .await;
    let image = match result {
        Ok(Ok(image)) => image,
        Ok(Err(status)) => return deny(status),
        Err(_) => return deny(StatusCode::SERVICE_UNAVAILABLE),
    };
    let mut response = ([(header::CONTENT_TYPE, image.media_type)], image.bytes).into_response();
    response.headers_mut().insert(
        "cross-origin-resource-policy",
        HeaderValue::from_static("same-origin"),
    );
    super::super::free_response(super::private_response(response, &[]))
}
