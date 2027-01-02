//! Explicitly attached encrypted FREE reader shell configuration.
//! A shell exposes no key or text; the actual grant always repeats the ACL.
use crate::pages::{FreeReaderTransport, SavedFreeTransport};
use axum::http::StatusCode;
use std::sync::Arc;
use tor_contracts::paid_delivery::{
    ChapterVersionRef, DeliveryError, PositiveId, SelectedCipherPlacement,
    SelectedSingleDeliveryPort, VerifiedChapterSourcePort,
};
use tor_reading::{
    repositories::free_s3_ref::PgFreeS3Ref,
    services::paid_delivery::{
        AssetBearingFreePort, CurrentEncryptedFreePort, CurrentFreeAccess, SavedEncryptedFreePort,
    },
};

#[derive(Clone)]
pub(crate) struct EncryptedFreeShell {
    references: PgFreeS3Ref,
    origin: String,
    source: Option<Arc<dyn VerifiedChapterSourcePort>>,
    allow_assets: bool,
    selected_only: bool,
    direct: Option<Arc<dyn SelectedSingleDeliveryPort>>,
}

impl EncryptedFreeShell {
    #[cfg(feature = "s3-free")]
    pub(crate) fn new(
        references: PgFreeS3Ref,
        origin: String,
        source: Option<Arc<dyn VerifiedChapterSourcePort>>,
        allow_assets: bool,
    ) -> Self {
        Self {
            references,
            origin,
            source,
            allow_assets,
            selected_only: false,
            direct: None,
        }
    }

    #[cfg(feature = "s3-free")]
    pub(crate) fn selected_only(mut self) -> Self {
        self.selected_only = true;
        self
    }

    #[cfg(feature = "s3-free")]
    pub(crate) fn hybrid(mut self, direct: Arc<dyn SelectedSingleDeliveryPort>) -> Self {
        self.selected_only = true;
        self.direct = Some(direct);
        self
    }

    pub(crate) fn seo_source(
        &self,
    ) -> Option<crate::seo_http::chapter_delivery::EncryptedSeoSource<'_>> {
        Some((&self.references, self.source.as_deref()?))
    }

    pub(crate) async fn current_transport(
        &self,
        chapter: u64,
        version: u64,
        digest: Option<&[u8; 32]>,
        requires_same_origin: bool,
    ) -> Result<FreeReaderTransport<'_>, StatusCode> {
        let pinned = identity(
            i64::try_from(chapter).map_err(|_| StatusCode::NOT_FOUND)?,
            i64::try_from(version).map_err(|_| StatusCode::NOT_FOUND)?,
        )?;
        let Some(record) = self
            .references
            .current_encrypted_free(pinned.chapter_id, digest)
            .await
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        else {
            if self.allow_assets
                && let Some(record) = self
                    .references
                    .current_with_assets(pinned.chapter_id, digest)
                    .await
                    .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
            {
                if record.pinned != pinned
                    || requires_same_origin != (record.access == CurrentFreeAccess::Restricted)
                {
                    return Err(StatusCode::CONFLICT);
                }
                if self.source.is_none()
                    || (record.access != CurrentFreeAccess::Open && digest.is_none())
                {
                    return Err(StatusCode::SERVICE_UNAVAILABLE);
                }
                return Ok(FreeReaderTransport::CipherAssets {
                    restricted: requires_same_origin,
                });
            }
            // Existing plaintext SINGLE/PACK transports stay unchanged.
            return Ok(FreeReaderTransport::Legacy(requires_same_origin));
        };
        if record.pinned != pinned
            || requires_same_origin != (record.access == CurrentFreeAccess::Restricted)
        {
            return Err(StatusCode::CONFLICT);
        }
        if self.selected_only {
            // Restricted editions, illustrated FREE and saved archives keep
            // their existing source policy. Only current text-only FREE may
            // use the guarded direct SINGLE transport.
            if self.source.is_none()
                || (record.access != CurrentFreeAccess::Open && digest.is_none())
            {
                return Err(StatusCode::SERVICE_UNAVAILABLE);
            }
            if !requires_same_origin && let Some(direct) = self.direct.as_ref() {
                let placement =
                    direct
                        .placement(&record.encrypted)
                        .await
                        .map_err(|error| match error {
                            DeliveryError::Conflict => StatusCode::CONFLICT,
                            _ => StatusCode::SERVICE_UNAVAILABLE,
                        })?;
                if matches!(placement, SelectedCipherPlacement::Single { .. }) {
                    return Ok(FreeReaderTransport::Cipher {
                        origin: &self.origin,
                        source_available: true,
                    });
                }
            }
            return Ok(FreeReaderTransport::CipherAssets {
                restricted: requires_same_origin,
            });
        }
        // Never downgrade a restricted shell to a bearer capability or to
        // a PACK plan for a different physical representation.
        if requires_same_origin {
            return if self.source.is_some() && digest.is_some() {
                Ok(FreeReaderTransport::CipherRestricted)
            } else {
                Err(StatusCode::SERVICE_UNAVAILABLE)
            };
        }
        if record.access == CurrentFreeAccess::Authenticated && digest.is_none() {
            return Err(StatusCode::NOT_FOUND);
        }
        Ok(FreeReaderTransport::Cipher {
            origin: &self.origin,
            source_available: self.source.is_some(),
        })
    }

    pub(crate) async fn saved_transport(
        &self,
        actor: i64,
        chapter: i64,
        version: i64,
        digest: &[u8; 32],
    ) -> Result<SavedFreeTransport<'_>, StatusCode> {
        let pinned = identity(chapter, version)?;
        let Some(record) = self
            .references
            .saved_encrypted_free(pinned, digest)
            .await
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
        else {
            if self.allow_assets
                && let Some(record) = self
                    .references
                    .saved_with_assets(pinned, digest)
                    .await
                    .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?
            {
                if record.pinned != pinned || record.actor.get() != actor {
                    return Err(StatusCode::CONFLICT);
                }
                if self.source.is_none() {
                    return Err(StatusCode::SERVICE_UNAVAILABLE);
                }
                return Ok(SavedFreeTransport::CipherAssets);
            }
            return Ok(SavedFreeTransport::Legacy);
        };
        if record.pinned != pinned || record.actor.get() != actor {
            return Err(StatusCode::CONFLICT);
        }
        if self.selected_only {
            if self.source.is_none() {
                return Err(StatusCode::SERVICE_UNAVAILABLE);
            }
            return Ok(SavedFreeTransport::CipherAssets);
        }
        Ok(SavedFreeTransport::Cipher(&self.origin))
    }
}

fn identity(chapter: i64, version: i64) -> Result<ChapterVersionRef, StatusCode> {
    Ok(ChapterVersionRef {
        chapter_id: PositiveId::new(chapter).map_err(|_| StatusCode::NOT_FOUND)?,
        version_id: PositiveId::new(version).map_err(|_| StatusCode::NOT_FOUND)?,
    })
}
