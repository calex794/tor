//! C metadata for a D-authorized frozen encrypted FREE edition.
//! This method is not an entitlement; only the private Layer source uses it.
use super::{current_encrypted::decode_edition, PgFreeS3Ref};
use sqlx::Row;
use tor_contracts::paid_delivery::{ChapterVersionRef, DeliveryError, EncryptedObjectRef};

type ExactEdition = (ChapterVersionRef, EncryptedObjectRef, [u8; 32]);

impl PgFreeS3Ref {
    /// A legacy edition with no bodyless encrypted object returns None.
    /// A malformed encrypted candidate is terminal, not legacy fallback.
    /// Illustrated Layer editions need a separately authorized asset renderer.
    pub async fn archived_encrypted_free_metadata_only(
        &self,
        pinned: ChapterVersionRef,
    ) -> Result<Option<ExactEdition>, DeliveryError> {
        self.archived_encrypted_scope(pinned, false).await
    }

    /// Server-only asset authority. The caller must resolve the live Layer
    /// entitlement independently and repeat it after object I/O.
    pub async fn archived_encrypted_free_with_assets(
        &self,
        pinned: ChapterVersionRef,
    ) -> Result<Option<ExactEdition>, DeliveryError> {
        self.archived_encrypted_scope(pinned, true).await
    }

    async fn archived_encrypted_scope(
        &self,
        pinned: ChapterVersionRef,
        include_assets: bool,
    ) -> Result<Option<ExactEdition>, DeliveryError> {
        let row = sqlx::query(
            "SELECT v.chapter_id,v.id AS version_id,v.content_sha256,
                    o.id::text AS object_id,o.sha256_ciphertext,o.size_bytes,
                    o.object_nonce,o.object_aad,o.kek_id,
                    COALESCE(
                      c.visibility='public' AND c.access_level='free' AND c.price_amount=0
                      AND NOT c.admin_hold AND NOT c.is_deleted
                      AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
                      AND b.visibility_status='active' AND NOT b.admin_hold AND NOT b.is_deleted
                      AND o.state='attached' AND o.object_kind='chapter' AND o.codec='gzip'
                      AND o.verified_at IS NOT NULL AND o.attached_at IS NOT NULL
                      AND o.plaintext_sha256=v.content_sha256
                      AND EXISTS (SELECT 1 FROM book_layer_free_archive_versions a
                        JOIN book_ordinary_deletion_requests req
                          ON req.book_id=a.book_id AND req.request_revision=a.request_revision
                        WHERE a.book_id=b.id AND a.chapter_id=c.id AND a.version_id=v.id
                          AND ((b.lifecycle_status='pending_deletion'
                            AND b.lifecycle_revision=req.request_revision)
                           OR (b.lifecycle_status='ordinary_deleted'
                            AND b.ordinary_deleted_at IS NOT NULL
                            AND b.lifecycle_revision=req.request_revision+1)))
                      AND EXISTS (SELECT 1 FROM chapter_encrypted_release_events r
                        WHERE r.chapter_id=c.id AND r.version_id=v.id
                          AND r.storage_object_id=o.id)
                      AND EXISTS (SELECT 1 FROM chapter_reader_manifests m
                        WHERE m.chapter_id=c.id AND m.version_id=v.id
                          AND m.storage_object_id=o.id AND m.content_sha256=v.content_sha256)
                      AND NOT EXISTS (SELECT 1 FROM free_chapter_storage_objects f
                        WHERE f.chapter_id=c.id AND f.version_id=v.id)
                      AND NOT EXISTS (SELECT 1 FROM free_edition_active_storage a
                        WHERE a.chapter_id=c.id AND a.version_id=v.id)
                      AND ($3 OR NOT EXISTS (SELECT 1 FROM chapter_version_assets image
                        WHERE image.chapter_id=c.id AND image.version_id=v.id)),false) AS valid
             FROM chapter_versions v
             JOIN chapters c ON c.id=v.chapter_id
             JOIN books b ON b.id=c.book_id
             LEFT JOIN storage_objects o ON o.id=v.storage_object_id
             WHERE v.chapter_id=$1 AND v.id=$2
               AND v.body_markdown IS NULL AND v.storage_object_id IS NOT NULL",
        )
        .bind(pinned.chapter_id.get())
        .bind(pinned.version_id.get())
        .bind(include_assets)
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| DeliveryError::Unavailable)?;
        row.map(|row| {
            if !row
                .try_get::<bool, _>("valid")
                .map_err(|_| DeliveryError::Unavailable)?
            {
                return Err(DeliveryError::Unavailable);
            }
            decode_edition(&row)
        })
        .transpose()
    }
}
