//! DROP-U1e: authenticated server-side read of an exact encrypted edition.
//! C owns the live reading entitlement; G never issues one. This port
//! returns only verified text to a trusted caller, not a DEK or signed URL.
use super::PgPrivateDelivery;
use crate::{
    domain::{
        object_keys::PrivateObjectKey,
        provider::{valid_ciphertext_size, StorageError},
    },
    repositories::encrypted_pack_catalog::PgEncryptedPackCatalog,
    services::{
        crypto::{chapter_aad, open_registered_paid_chapter, RegisteredPaidChapter},
        encrypted_pack::{EncryptedPackFrameStore, EncryptedPackMember},
        free_pack_read::PackReadDeadline,
        provider::PrivateObjectStore,
    },
};
use async_trait::async_trait;
use sqlx::Row;
use std::sync::Arc;
use tor_contracts::paid_delivery::{
    ChapterVersionRef, ContentCodec, DeliveryError, EncryptedObjectKind, EncryptedObjectRef,
    ObjectId, VerifiedAssetSource, VerifiedAssetSourcePort, VerifiedChapterSourcePort,
};

#[async_trait]
impl<S: PrivateObjectStore> VerifiedChapterSourcePort for PgPrivateDelivery<S> {
    async fn read_verified_chapter(
        &self,
        pinned: ChapterVersionRef,
        encrypted: &EncryptedObjectRef,
        plaintext_sha256: &[u8; 32],
    ) -> Result<String, DeliveryError> {
        self.read_verified_chapter_inner(pinned, encrypted, plaintext_sha256, None)
            .await
    }
}

/// Explicit opt-in source only: cannot issue a signed URL or a scoped DEK.
/// Existing PgPrivateDelivery callers remain on the canonical SINGLE path.
pub struct PgSelectedChapterSource<S> {
    delivery: Arc<PgPrivateDelivery<S>>,
    pack_store: Arc<dyn EncryptedPackFrameStore>,
}

impl<S: PrivateObjectStore> PgSelectedChapterSource<S> {
    pub fn new(
        delivery: Arc<PgPrivateDelivery<S>>,
        pack_store: Arc<dyn EncryptedPackFrameStore>,
    ) -> Self {
        Self {
            delivery,
            pack_store,
        }
    }

    /// The same configured G instance verifies exact immutable image bytes.
    /// This physical read is not an entitlement or a signing capability.
    pub async fn read_verified_edition_asset(
        &self,
        pinned: ChapterVersionRef,
        body: &ObjectId,
        encrypted: &EncryptedObjectRef,
    ) -> Result<VerifiedAssetSource, DeliveryError> {
        self.delivery
            .read_verified_free_edition_asset(pinned, body, encrypted)
            .await
    }
}

#[async_trait]
impl<S: PrivateObjectStore> VerifiedChapterSourcePort for PgSelectedChapterSource<S> {
    async fn read_verified_chapter(
        &self,
        pinned: ChapterVersionRef,
        encrypted: &EncryptedObjectRef,
        plaintext_sha256: &[u8; 32],
    ) -> Result<String, DeliveryError> {
        PackReadDeadline::start()
            .wait(self.delivery.read_verified_chapter_inner(
                pinned,
                encrypted,
                plaintext_sha256,
                Some(self.pack_store.as_ref()),
            ))
            .await
            .map_err(placement_error)?
    }
}

fn placement_error(error: StorageError) -> DeliveryError {
    match error {
        StorageError::Conflict => DeliveryError::Conflict,
        _ => DeliveryError::Unavailable,
    }
}

impl<S: PrivateObjectStore> PgPrivateDelivery<S> {
    async fn read_verified_chapter_inner(
        &self,
        pinned: ChapterVersionRef,
        encrypted: &EncryptedObjectRef,
        plaintext_sha256: &[u8; 32],
        pack_store: Option<&dyn EncryptedPackFrameStore>,
    ) -> Result<String, DeliveryError> {
        if encrypted.object.kind != EncryptedObjectKind::Chapter
            || encrypted.codec != ContentCodec::Gzip
            || !valid_ciphertext_size(&encrypted.object)
            || *plaintext_sha256 == [0; 32]
            || encrypted.aad != chapter_aad(pinned, &encrypted.object.object_id, plaintext_sha256)
        {
            return Err(DeliveryError::Invalid);
        }
        let object_bytes =
            i64::try_from(encrypted.object.size_bytes).map_err(|_| DeliveryError::Invalid)?;
        let key =
            PrivateObjectKey::for_object(EncryptedObjectKind::Chapter, &encrypted.object.object_id);
        // Exact edition, registry, release and manifest must agree. Neither
        // tariff nor the existence of this object is a reading entitlement.
        let row = sqlx::query(
            "SELECT o.encrypted_dek,o.wrap_nonce
             FROM chapter_versions v
             JOIN storage_objects o ON o.id=v.storage_object_id
             JOIN chapter_encrypted_release_events released
               ON released.chapter_id=v.chapter_id AND released.version_id=v.id
              AND released.storage_object_id=o.id
             JOIN chapter_reader_manifests m
               ON m.chapter_id=v.chapter_id AND m.version_id=v.id
              AND m.storage_object_id=o.id AND m.content_sha256=v.content_sha256
             WHERE v.chapter_id=$1 AND v.id=$2 AND o.id=$3::uuid
               AND v.body_markdown IS NULL AND v.content_sha256=$4
               AND o.plaintext_sha256=$4 AND o.sha256_ciphertext=$5
               AND o.size_bytes=$6 AND o.object_nonce=$7 AND o.object_aad=$8
               AND o.kek_id=$9 AND o.bucket=$10 AND o.object_key=$11
               AND o.state='attached' AND o.object_kind='chapter' AND o.codec='gzip'
               AND o.verified_at IS NOT NULL AND o.attached_at IS NOT NULL",
        )
        .bind(pinned.chapter_id.get())
        .bind(pinned.version_id.get())
        .bind(encrypted.object.object_id.as_str())
        .bind(plaintext_sha256.as_slice())
        .bind(encrypted.object.sha256_ciphertext.as_slice())
        .bind(object_bytes)
        .bind(encrypted.nonce.as_slice())
        .bind(&encrypted.aad)
        .bind(&encrypted.wrapped_key_id)
        .bind(&self.private_bucket)
        .bind(key.as_str())
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| DeliveryError::Unavailable)?
        .ok_or(DeliveryError::Unavailable)?;
        let wrapped: Vec<u8> = row
            .try_get("encrypted_dek")
            .map_err(|_| DeliveryError::Unavailable)?;
        let wrap_nonce: Vec<u8> = row
            .try_get("wrap_nonce")
            .map_err(|_| DeliveryError::Unavailable)?;
        let wrap_nonce: [u8; 12] = wrap_nonce
            .try_into()
            .map_err(|_| DeliveryError::Unavailable)?;
        let selected = match pack_store {
            Some(store) => {
                let catalog = PgEncryptedPackCatalog::new(self.pool.clone());
                let member = EncryptedPackMember {
                    pinned,
                    object: encrypted.object.clone(),
                };
                let before = catalog
                    .selection(&member, &self.private_bucket)
                    .await
                    .map_err(placement_error)?;
                Some((catalog, member, before, store))
            }
            None => None,
        };
        let ciphertext = match &selected {
            Some((_, _, before, store)) if before.pack.is_some() => {
                let frame = before.pack.as_ref().ok_or(DeliveryError::Unavailable)?;
                store
                    .fetch_encrypted_frame(frame)
                    .await
                    .map_err(placement_error)?
            }
            _ => self
                .store
                .get_verified(&encrypted.object)
                .await
                .map_err(|_| DeliveryError::Unavailable)?,
        };
        let opened = open_registered_paid_chapter(
            RegisteredPaidChapter {
                version: pinned,
                object_id: &encrypted.object.object_id,
                ciphertext_len: encrypted.object.size_bytes,
                ciphertext_sha256: &encrypted.object.sha256_ciphertext,
                plaintext_sha256,
                object_nonce: &encrypted.nonce,
                aad: &encrypted.aad,
                wrapped_dek: &wrapped,
                wrap_nonce: &wrap_nonce,
                kek_id: &encrypted.wrapped_key_id,
            },
            &ciphertext,
            &self.keyring,
        )
        .map_err(|_| DeliveryError::Unavailable)?;
        if let Some((catalog, member, before, _)) = selected {
            let after = catalog
                .selection(&member, &self.private_bucket)
                .await
                .map_err(placement_error)?;
            if after != before {
                return Err(DeliveryError::Conflict);
            }
        }
        // C/D still recheck the complete authorization after this returns.
        Ok(opened.as_str().to_owned())
    }
}
