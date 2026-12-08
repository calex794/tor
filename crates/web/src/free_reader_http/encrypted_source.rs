//! DROP-U1e: reuse the existing FREE same-origin source route.
//! No new API route, signed URL or direct browser key for restricted text.
use super::{free_source_response_with_metadata, FreeGrantState};
use axum::{
    http::{Method, StatusCode},
    response::Response,
};
use std::{sync::Arc, time::Duration};
use tor_contracts::paid_delivery::{
    ChapterVersionRef, DeliveryError, PositiveId, VerifiedChapterSourcePort,
};
use tor_reading::services::paid_delivery::{
    read_current_encrypted_free_asset_body, read_current_encrypted_free_source,
    read_saved_encrypted_free_asset_body, AssetBearingFreePort, CurrentEncryptedFreePort,
    CurrentEncryptedFreeRef, CurrentFreeAccess,
};

#[derive(Clone)]
pub(super) struct EncryptedFreeSource {
    pub(super) source: Arc<dyn VerifiedChapterSourcePort>,
    pub(super) allow_assets: bool,
}

fn status(error: DeliveryError) -> StatusCode {
    match error {
        DeliveryError::Hidden | DeliveryError::Denied => StatusCode::NOT_FOUND,
        DeliveryError::Conflict => StatusCode::CONFLICT,
        _ => StatusCode::SERVICE_UNAVAILABLE,
    }
}

impl EncryptedFreeSource {
    pub(super) async fn serve_saved(
        &self,
        state: &FreeGrantState,
        chapter: i64,
        version: i64,
        digest: Option<&[u8; 32]>,
    ) -> Result<Option<Response>, StatusCode> {
        if !self.allow_assets {
            return Ok(None);
        }
        let digest = digest.ok_or(StatusCode::NOT_FOUND)?;
        let pinned = ChapterVersionRef {
            chapter_id: PositiveId::new(chapter).map_err(|_| StatusCode::NOT_FOUND)?,
            version_id: PositiveId::new(version).map_err(|_| StatusCode::NOT_FOUND)?,
        };
        let result = tokio::time::timeout(
            Duration::from_secs(10),
            read_saved_encrypted_free_asset_body(
                &state.references,
                self.source.as_ref(),
                pinned,
                digest,
            ),
        )
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        .map_err(status)?;
        Ok(result.map(|(body, sha)| {
            let size = body.len() as u64;
            free_source_response_with_metadata(body.into_bytes(), version, &sha, size)
        }))
    }

    async fn lookup(
        &self,
        state: &FreeGrantState,
        chapter: PositiveId,
        digest: Option<&[u8; 32]>,
    ) -> Result<Option<CurrentEncryptedFreeRef>, DeliveryError> {
        if self.allow_assets {
            state.references.current_with_assets(chapter, digest).await
        } else {
            state
                .references
                .current_encrypted_free(chapter, digest)
                .await
        }
    }

    pub(super) async fn serve_current(
        &self,
        state: &FreeGrantState,
        chapter: i64,
        digest: Option<&[u8; 32]>,
        method: &Method,
    ) -> Result<Option<Response>, StatusCode> {
        let chapter_id = PositiveId::new(chapter).map_err(|_| StatusCode::NOT_FOUND)?;
        let authority = &state.references;
        let Some(initial) = self
            .lookup(state, chapter_id, digest)
            .await
            .map_err(status)?
        else {
            return Ok(None);
        };
        // Once selected, an encrypted edition never falls back to another
        // source after policy change, corruption or provider failure.
        let body = tokio::time::timeout(Duration::from_secs(10), async {
            if self.allow_assets {
                read_current_encrypted_free_asset_body(
                    authority,
                    self.source.as_ref(),
                    initial.pinned,
                    digest,
                )
                .await
            } else {
                read_current_encrypted_free_source(
                    authority,
                    self.source.as_ref(),
                    initial.pinned,
                    digest,
                )
                .await
            }
        })
        .await
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        .map_err(status)?
        .ok_or(StatusCode::NOT_FOUND)?;

        let actor = match digest {
            Some(digest) => state
                .accounts
                .active_session_user(digest)
                .await
                .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
                .ok_or(StatusCode::UNAUTHORIZED)
                .map(Some)?,
            None if initial.access != CurrentFreeAccess::Open => return Err(StatusCode::NOT_FOUND),
            None => None,
        };
        if *method == Method::GET {
            if let Some(actor) = actor {
                state
                    .opened
                    .issue_intent(
                        actor,
                        chapter,
                        initial.pinned.version_id.get(),
                        initial.plaintext_sha256,
                    )
                    .await
                    .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
            }
        }
        match self
            .lookup(state, chapter_id, digest)
            .await
            .map_err(status)?
        {
            None => return Err(StatusCode::NOT_FOUND),
            Some(current) if current != initial => return Err(StatusCode::CONFLICT),
            Some(_) => {}
        }
        // Do not create a historical pin and then deny the response on a
        // subsequent authority check. The existing capture transaction
        // repeats the session and reading eligibility checks under lock.
        if *method == Method::GET {
            if let Some(actor) = actor {
                let recorded = state
                    .opened
                    .record_for_session(actor, chapter, initial.pinned.version_id.get(), digest)
                    .await
                    .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
                if !recorded {
                    return Err(StatusCode::NOT_FOUND);
                }
            }
        }
        let size = body.len() as u64;
        Ok(Some(free_source_response_with_metadata(
            body.into_bytes(),
            initial.pinned.version_id.get(),
            &initial.plaintext_sha256,
            size,
        )))
    }
}
