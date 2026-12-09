//! C-08: actor-owned saved encrypted edition. Current tariff is not a right.
use super::{current_encrypted::decode_edition, PgFreeS3Ref};
use crate::services::paid_delivery::{SavedEncryptedFreePort, SavedEncryptedFreeRef};
use async_trait::async_trait;
use sqlx::Row;
use tor_contracts::paid_delivery::{ChapterVersionRef, DeliveryError, PositiveId};

#[async_trait]
impl SavedEncryptedFreePort for PgFreeS3Ref {
    async fn saved_encrypted_free(
        &self,
        pinned: ChapterVersionRef,
        session_digest: &[u8; 32],
    ) -> Result<Option<SavedEncryptedFreeRef>, DeliveryError> {
        self.saved_encrypted_scope(pinned, session_digest, false)
            .await
    }
}

impl PgFreeS3Ref {
    pub(super) async fn saved_encrypted_scope(
        &self,
        pinned: ChapterVersionRef,
        session_digest: &[u8; 32],
        include_assets: bool,
    ) -> Result<Option<SavedEncryptedFreeRef>, DeliveryError> {
        // Keep the existing saved FREE authority, independent of the current
        // publication, tariff and guest mode. No fallback to a different edition.
        let row = sqlx::query(
            "SELECT pin.user_id AS actor,c.id AS chapter_id,v.id AS version_id,
                    v.content_sha256,o.id::text AS object_id,o.sha256_ciphertext,
                    o.size_bytes,o.object_nonce,o.object_aad,o.kek_id
             FROM reader_saved_free_chapters pin
             JOIN chapters c ON c.id=pin.chapter_id
             JOIN books b ON b.id=c.book_id
             JOIN users u ON u.id=pin.user_id AND u.account_state='active'
             JOIN sessions sess ON sess.user_id=u.id AND sess.token_hash=$3::bytea
               AND sess.revoked_at IS NULL AND sess.expires_at>now()
             JOIN chapter_versions v ON v.chapter_id=c.id AND v.id=pin.version_id
             JOIN storage_objects o ON o.id=v.storage_object_id
               AND o.plaintext_sha256=v.content_sha256
             JOIN chapter_encrypted_release_events released
               ON released.chapter_id=c.id AND released.version_id=v.id
              AND released.storage_object_id=o.id
             JOIN chapter_reader_manifests m
               ON m.chapter_id=c.id AND m.version_id=v.id
              AND m.storage_object_id=o.id AND m.content_sha256=v.content_sha256
             WHERE pin.chapter_id=$1 AND pin.version_id=$2
               AND c.visibility='public' AND NOT c.admin_hold AND NOT c.is_deleted
               AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
               AND b.visibility_status='active' AND NOT b.admin_hold AND NOT b.is_deleted
               AND (b.visibility='public' OR b.lifecycle_status='pending_deletion'
                 OR (b.lifecycle_status='ordinary_deleted' AND b.ordinary_deleted_at IS NOT NULL))
               AND (b.access_level='basic' OR (b.access_level='adult' AND u.adult_enabled)
                 OR (b.access_level='pro_adult' AND EXISTS (
                   SELECT 1 FROM user_level_grants g WHERE g.user_id=u.id
                     AND g.level='pro_adult' AND g.is_active)))
               AND v.body_markdown IS NULL
               AND o.state='attached' AND o.object_kind='chapter' AND o.codec='gzip'
               AND o.verified_at IS NOT NULL AND o.attached_at IS NOT NULL
               AND NOT EXISTS (SELECT 1 FROM free_chapter_storage_objects f
                 WHERE f.chapter_id=c.id AND f.version_id=v.id)
               AND NOT EXISTS (SELECT 1 FROM free_edition_active_storage a
                 WHERE a.chapter_id=c.id AND a.version_id=v.id)
               AND ($4 OR NOT EXISTS (SELECT 1 FROM chapter_version_assets image
                 WHERE image.chapter_id=c.id AND image.version_id=v.id))",
        )
        .bind(pinned.chapter_id.get())
        .bind(pinned.version_id.get())
        .bind(session_digest.as_slice())
        .bind(include_assets)
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| DeliveryError::Unavailable)?;
        row.map(|row| {
            let actor: i64 = row
                .try_get("actor")
                .map_err(|_| DeliveryError::Unavailable)?;
            let (pinned, encrypted, plaintext_sha256) = decode_edition(&row)?;
            Ok(SavedEncryptedFreeRef {
                actor: PositiveId::new(actor).map_err(|_| DeliveryError::Unavailable)?,
                pinned,
                encrypted,
                plaintext_sha256,
            })
        })
        .transpose()
    }
}
