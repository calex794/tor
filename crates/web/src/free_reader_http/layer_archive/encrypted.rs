//! DROP-U1q: explicit private archived Layer FREE source, no new route.
use super::super::{free_source_response_with_metadata, FreeGrantState};
use super::actor;
use axum::{
    http::{header, HeaderMap, HeaderValue, StatusCode},
    response::Response,
    Extension, Router,
};
use sha2::{Digest, Sha256};
use std::{sync::Arc, time::Duration};
use tor_contracts::paid_delivery::{
    ChapterVersionRef, DeliveryError, EncryptedObjectRef, PositiveId, VerifiedChapterSourcePort,
};

#[derive(Clone)]
pub(in super::super) struct LayerEncryptedSource(Arc<dyn VerifiedChapterSourcePort>);

/// No normal startup caller. Attach only to an explicitly enabled
/// private archive router, never to public or paid grant authorization.
pub fn with_encrypted_layer_source(
    app: Router,
    source: Arc<dyn VerifiedChapterSourcePort>,
) -> Router {
    app.layer(Extension(LayerEncryptedSource(source)))
}

fn status(error: DeliveryError) -> StatusCode {
    match error {
        DeliveryError::Hidden | DeliveryError::Denied => StatusCode::NOT_FOUND,
        DeliveryError::Conflict => StatusCode::CONFLICT,
        _ => StatusCode::SERVICE_UNAVAILABLE,
    }
}

type ExactEdition = (ChapterVersionRef, EncryptedObjectRef, [u8; 32]);

async fn resolve(
    state: &FreeGrantState,
    viewer: PositiveId,
    chapter: PositiveId,
    illustrated: bool,
) -> Result<Option<ExactEdition>, StatusCode> {
    let version = state
        .layer
        .archived_free_version(viewer, chapter)
        .await
        .map_err(status)?
        .ok_or(StatusCode::NOT_FOUND)?;
    let pinned = ChapterVersionRef {
        chapter_id: chapter,
        version_id: version,
    };
    if illustrated {
        state
            .references
            .archived_encrypted_free_with_assets(pinned)
            .await
    } else {
        state
            .references
            .archived_encrypted_free_metadata_only(pinned)
            .await
    }
    .map_err(status)
}

impl LayerEncryptedSource {
    pub(super) async fn serve(
        &self,
        state: &FreeGrantState,
        headers: &HeaderMap,
        viewer: PositiveId,
        chapter: PositiveId,
        illustrated: bool,
    ) -> Result<Option<Response>, StatusCode> {
        if headers.contains_key(header::RANGE) || headers.contains_key(header::IF_RANGE) {
            return Err(StatusCode::BAD_REQUEST);
        }
        let _slot = state
            .source_slots
            .try_acquire()
            .map_err(|_| StatusCode::TOO_MANY_REQUESTS)?;
        tokio::time::timeout(Duration::from_secs(10), async {
            let Some(initial) = resolve(state, viewer, chapter, illustrated).await? else {
                return Ok(None);
            };
            let (pinned, encrypted, sha) = &initial;
            let body = self
                .0
                .read_verified_chapter(*pinned, encrypted, sha)
                .await
                .map_err(status)?;
            let digest: [u8; 32] = Sha256::digest(body.as_bytes()).into();
            if digest != *sha
                || body.is_empty()
                || body.len() > 200_000
                || body.chars().count() > 50_000
                || body.contains('\0')
            {
                return Err(StatusCode::SERVICE_UNAVAILABLE);
            }
            let after = resolve(state, viewer, chapter, illustrated).await?;
            if after.as_ref() != Some(&initial) {
                return Err(StatusCode::CONFLICT);
            }
            // Same actor, still-live original session; no new FREE pin.
            if actor(state, headers).await? != viewer {
                return Err(StatusCode::NOT_FOUND);
            }
            let size = body.len() as u64;
            let mut response = free_source_response_with_metadata(
                body.into_bytes(),
                pinned.version_id.get(),
                sha,
                size,
            );
            if illustrated {
                response.headers_mut().insert(
                    "x-tor-layer-assets",
                    HeaderValue::from_static("same-origin-v1"),
                );
            }
            Ok(Some(response))
        })
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
    }
}
