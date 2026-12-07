//! DROP-U1e: authenticated server-side read of an exact encrypted edition.
//! C owns the live reading entitlement; G never issues one. This port
//! returns only verified text to a trusted caller, not a DEK or signed URL.
use super::PgPrivateDelivery;
use crate::{
    domain::{object_keys::PrivateObjectKey, provider::valid_ciphertext_size},
    services::{
        crypto::{chapter_aad, open_registered_paid_chapter, RegisteredPaidChapter},
        provider::PrivateObjectStore,
    },
};
use async_trait::async_trait;
use sqlx::Row;
use tor_contracts::paid_delivery::{
    ChapterVersionRef, ContentCodec, DeliveryError, EncryptedObjectKind, EncryptedObjectRef,
    VerifiedChapterSourcePort,
};

#[async_trait]
impl<S: PrivateObjectStore> VerifiedChapterSourcePort for PgPrivateDelivery<S> {
    async fn read_verified_chapter(
        &self,
        pinned: ChapterVersionRef,
        encrypted: &EncryptedObjectRef,
        plaintext_sha256: &[u8; 32],
    ) -> Result<String, DeliveryError> {
        if encrypted.object.kind != EncryptedObjectKind::Chapter
            || encrypted.codec != ContentCodec::Gzip
            || !valid_ciphertext_size(&encrypted.object)
            || *plaintext_sha256 == [0; 32]
            || encrypted.aad
                != chapter_aad(pinned, &encrypted.object.object_id, plaintext_sha256)
        {
            return Err(DeliveryError::Invalid);
        }
        let key = PrivateObjectKey::for_object(
            EncryptedObjectKind::Chapter,
            &encrypted.object.object_id,
        );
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
        .bind(encrypted.object.size_bytes as i64)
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
        let ciphertext = self
            .store
            .get_verified(&encrypted.object)
            .await
            .map_err(|_| DeliveryError::Unavailable)?;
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
        Ok(opened.as_str().to_owned())
    }
}
