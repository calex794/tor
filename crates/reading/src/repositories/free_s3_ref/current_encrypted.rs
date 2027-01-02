//! DROP-U1: resolve exact current bodyless encrypted SINGLE with live FREE ACL.
//! Historical purchase, saved FREE and Layer lookups remain independent.
use super::PgFreeS3Ref;
use crate::services::paid_delivery::{
    CurrentEncryptedFreePort, CurrentEncryptedFreeRef, CurrentFreeAccess,
};
use async_trait::async_trait;
use sqlx::{postgres::PgRow, Row};
use tor_contracts::paid_delivery::{
    ChapterVersionRef, ContentCodec, DeliveryError, EncryptedObjectKind, EncryptedObjectRef,
    ObjectId, ObjectRef, PositiveId,
};

#[async_trait]
impl CurrentEncryptedFreePort for PgFreeS3Ref {
    async fn current_encrypted_free(
        &self,
        chapter: PositiveId,
        session_digest: Option<&[u8; 32]>,
    ) -> Result<Option<CurrentEncryptedFreeRef>, DeliveryError> {
        self.current_encrypted_scope(chapter, session_digest, false)
            .await
    }
}

impl PgFreeS3Ref {
    pub(super) async fn current_encrypted_scope(
        &self,
        chapter: PositiveId,
        session_digest: Option<&[u8; 32]>,
        include_assets: bool,
    ) -> Result<Option<CurrentEncryptedFreeRef>, DeliveryError> {
        // Use the existing AUTH-READ decision in the same PG snapshot as
        // the current publication. Do not select an arbitrary version, a
        // staged object, plaintext fallback or a second physical placement.
        let row = sqlx::query(
            "SELECT c.id AS chapter_id,v.id AS version_id,
                    v.content_sha256,o.id::text AS object_id,o.sha256_ciphertext,
                    o.size_bytes,o.object_nonce,o.object_aad,o.kek_id,
                    c.edit_revision::bigint AS chapter_revision,
                    b.guest_policy_revision::bigint AS policy_revision,acl.decision
             FROM chapters c
             JOIN books b ON b.id=c.book_id
             JOIN chapter_publications p ON p.chapter_id=c.id
             JOIN chapter_versions v ON v.chapter_id=c.id AND v.id=p.version_id
             JOIN storage_objects o ON o.id=v.storage_object_id
               AND o.plaintext_sha256=v.content_sha256
             JOIN chapter_encrypted_release_events released
               ON released.chapter_id=c.id AND released.version_id=v.id
              AND released.storage_object_id=o.id
             JOIN chapter_reader_manifests m
               ON m.chapter_id=c.id AND m.version_id=v.id
              AND m.storage_object_id=o.id AND m.content_sha256=v.content_sha256
             CROSS JOIN LATERAL (
                 SELECT tor_book_current_free_decision(
                    b.id,b.visibility,b.lifecycle_status,b.lifecycle_revision,b.owner_user_id,$2::bytea,
                    auth_read_free_decision(
                    b.guest_read_mode,b.guest_open_through_chapter_no,
                    b.guest_preview_percent,b.guest_policy_revision,
                    c.chapter_no,b.access_level,$2::bytea
                 )
                 ) AS decision
             ) acl
             WHERE c.id=$1 AND c.visibility='public' AND c.access_level='free'
               AND c.price_amount=0 AND NOT c.admin_hold AND NOT c.is_deleted
               AND (c.reader_released_at IS NULL OR c.reader_released_at<=now())
               AND b.visibility_status='active'
               AND NOT b.admin_hold AND NOT b.is_deleted
               AND acl.decision IN ('full_open','full_authenticated','full_restricted')
               AND v.body_markdown IS NULL
               AND o.state='attached' AND o.object_kind='chapter' AND o.codec='gzip'
               AND o.verified_at IS NOT NULL AND o.attached_at IS NOT NULL
               AND NOT EXISTS (SELECT 1 FROM free_chapter_storage_objects f
                 WHERE f.chapter_id=c.id AND f.version_id=v.id)
               AND NOT EXISTS (SELECT 1 FROM free_edition_active_storage a
                 WHERE a.chapter_id=c.id AND a.version_id=v.id)
               AND ($3 OR NOT EXISTS (SELECT 1 FROM chapter_version_assets image
                 WHERE image.chapter_id=c.id AND image.version_id=v.id))",
        )
        .bind(chapter.get())
        .bind(session_digest.map(|digest| digest.as_slice()))
        .bind(include_assets)
        .fetch_optional(&self.pool)
        .await
        .map_err(|_| DeliveryError::Unavailable)?;
        row.map(decode).transpose()
    }
}

fn decode(row: PgRow) -> Result<CurrentEncryptedFreeRef, DeliveryError> {
    let (pinned, encrypted, plaintext_sha256) = decode_edition(&row)?;
    let unavailable = |_| DeliveryError::Unavailable;
    let decision: String = row.try_get("decision").map_err(unavailable)?;
    let access = match decision.as_str() {
        "full_open" => CurrentFreeAccess::Open,
        "full_authenticated" => CurrentFreeAccess::Authenticated,
        "full_restricted" => CurrentFreeAccess::Restricted,
        _ => return Err(DeliveryError::Unavailable),
    };
    let chapter_revision: i64 = row.try_get("chapter_revision").map_err(unavailable)?;
    let policy_revision: i64 = row.try_get("policy_revision").map_err(unavailable)?;
    if chapter_revision < 0 || policy_revision < 0 {
        return Err(DeliveryError::Unavailable);
    }
    Ok(CurrentEncryptedFreeRef {
        pinned,
        encrypted,
        plaintext_sha256,
        chapter_revision,
        policy_revision,
        access,
    })
}

/// Shared decoding of a previously authorized exact edition; not an ACL.
pub(super) fn decode_edition(
    row: &PgRow,
) -> Result<(ChapterVersionRef, EncryptedObjectRef, [u8; 32]), DeliveryError> {
    let unavailable = |_| DeliveryError::Unavailable;
    let chapter: i64 = row.try_get("chapter_id").map_err(unavailable)?;
    let version: i64 = row.try_get("version_id").map_err(unavailable)?;
    let digest: Vec<u8> = row.try_get("content_sha256").map_err(unavailable)?;
    let ciphertext: Vec<u8> = row.try_get("sha256_ciphertext").map_err(unavailable)?;
    let nonce: Vec<u8> = row.try_get("object_nonce").map_err(unavailable)?;
    let object_id: String = row.try_get("object_id").map_err(unavailable)?;
    let size: i64 = row.try_get("size_bytes").map_err(unavailable)?;
    let object = ObjectRef::new(
        ObjectId::parse(&object_id).map_err(|_| DeliveryError::Unavailable)?,
        EncryptedObjectKind::Chapter,
        ciphertext
            .try_into()
            .map_err(|_| DeliveryError::Unavailable)?,
        size.try_into().map_err(|_| DeliveryError::Unavailable)?,
    )
    .map_err(|_| DeliveryError::Unavailable)?;
    let pinned = ChapterVersionRef {
        chapter_id: PositiveId::new(chapter).map_err(|_| DeliveryError::Unavailable)?,
        version_id: PositiveId::new(version).map_err(|_| DeliveryError::Unavailable)?,
    };
    let encrypted = EncryptedObjectRef {
        object,
        nonce: nonce.try_into().map_err(|_| DeliveryError::Unavailable)?,
        aad: row.try_get("object_aad").map_err(unavailable)?,
        wrapped_key_id: row.try_get("kek_id").map_err(unavailable)?,
        codec: ContentCodec::Gzip,
    };
    Ok((
        pinned,
        encrypted,
        digest.try_into().map_err(|_| DeliveryError::Unavailable)?,
    ))
}
