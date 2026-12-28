//! G server-only image source, independent of any signing capability.
use super::PgPrivateDelivery;
use crate::{
    domain::object_keys::PrivateObjectKey,
    services::{
        crypto::{open_registered_asset, RegisteredAsset},
        provider::PrivateObjectStore,
    },
};
use async_trait::async_trait;
use sqlx::Row;
use tor_contracts::paid_delivery::{
    ChapterVersionRef, ContentCodec, DeliveryError, EncryptedObjectKind, EncryptedObjectRef,
    ObjectId, VerifiedAssetSource, VerifiedAssetSourcePort,
};

#[async_trait]
impl<S: PrivateObjectStore> VerifiedAssetSourcePort for PgPrivateDelivery<S> {
    async fn read_verified_free_edition_asset(
        &self,
        pinned: ChapterVersionRef,
        body: &ObjectId,
        encrypted: &EncryptedObjectRef,
    ) -> Result<VerifiedAssetSource, DeliveryError> {
        if encrypted.object.kind != EncryptedObjectKind::ChapterAsset
            || encrypted.codec != ContentCodec::None
            || !(32..=8 * 1024 * 1024 + 16).contains(&encrypted.object.size_bytes)
            || encrypted.aad.is_empty()
        {
            return Err(DeliveryError::Invalid);
        }
        let object_bytes =
            i64::try_from(encrypted.object.size_bytes).map_err(|_| DeliveryError::Invalid)?;
        let key = PrivateObjectKey::for_object(
            EncryptedObjectKind::ChapterAsset,
            &encrypted.object.object_id,
        );
        // Exact immutable body, asset, release and manifest. This is only
        // physical membership: C separately owns current/saved authorization.
        let row = sqlx::query(
            "SELECT a.media_type,o.plaintext_sha256,o.encrypted_dek,o.wrap_nonce
             FROM chapter_version_assets a
             JOIN chapter_versions v ON v.id=a.version_id AND v.chapter_id=a.chapter_id
             JOIN storage_objects body ON body.id=v.storage_object_id
             JOIN storage_objects o ON o.id=a.storage_object_id
             JOIN chapters c ON c.id=v.chapter_id
             JOIN books b ON b.id=c.book_id
             JOIN chapter_encrypted_release_events r
               ON r.chapter_id=v.chapter_id AND r.version_id=v.id AND r.storage_object_id=body.id
             JOIN chapter_reader_manifests m
               ON m.chapter_id=v.chapter_id AND m.version_id=v.id
              AND m.storage_object_id=body.id AND m.content_sha256=v.content_sha256
             WHERE a.chapter_id=$1 AND a.version_id=$2 AND body.id=$3::uuid
               AND o.id=$4::uuid AND v.body_markdown IS NULL
               AND body.state='attached' AND body.object_kind='chapter' AND body.codec='gzip'
               AND body.plaintext_sha256=v.content_sha256
               AND body.verified_at IS NOT NULL AND body.attached_at IS NOT NULL
               AND o.state='attached' AND o.object_kind='chapter_asset' AND o.codec='none'
               AND o.verified_at IS NOT NULL AND o.attached_at IS NOT NULL
               AND o.sha256_ciphertext=$5 AND o.size_bytes=$6
               AND o.object_nonce=$7 AND o.object_aad=$8 AND o.kek_id=$9
               AND o.bucket=$10 AND o.object_key=$11
               AND NOT c.admin_hold AND NOT c.is_deleted
               AND NOT b.admin_hold AND NOT b.is_deleted
               AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())",
        )
        .bind(pinned.chapter_id.get())
        .bind(pinned.version_id.get())
        .bind(body.as_str())
        .bind(encrypted.object.object_id.as_str())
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
        let mime: String = row
            .try_get("media_type")
            .map_err(|_| DeliveryError::Unavailable)?;
        let media_type = match mime.as_str() {
            "image/png" => "image/png",
            "image/jpeg" => "image/jpeg",
            "image/webp" => "image/webp",
            _ => return Err(DeliveryError::Unavailable),
        };
        let sha: Vec<u8> = row
            .try_get("plaintext_sha256")
            .map_err(|_| DeliveryError::Unavailable)?;
        let plaintext_sha256 = sha.try_into().map_err(|_| DeliveryError::Unavailable)?;
        let wrapped: Vec<u8> = row
            .try_get("encrypted_dek")
            .map_err(|_| DeliveryError::Unavailable)?;
        let nonce: Vec<u8> = row
            .try_get("wrap_nonce")
            .map_err(|_| DeliveryError::Unavailable)?;
        let wrap_nonce = nonce.try_into().map_err(|_| DeliveryError::Unavailable)?;
        let ciphertext = self
            .store
            .get_verified(&encrypted.object)
            .await
            .map_err(|_| DeliveryError::Unavailable)?;
        let opened = open_registered_asset(
            RegisteredAsset {
                version: pinned,
                encrypted,
                plaintext_sha256: &plaintext_sha256,
                media_type,
                wrapped_dek: &wrapped,
                wrap_nonce: &wrap_nonce,
            },
            &ciphertext,
            &self.keyring,
        )
        .map_err(|_| DeliveryError::Unavailable)?;
        Ok(VerifiedAssetSource {
            media_type,
            bytes: opened.to_vec(),
        })
    }
}
