//! G-owned physical selector; no reading entitlement or live startup caller.
use super::{map_error, PgEncryptedPackCatalog};
use crate::{
    domain::provider::{valid_ciphertext_size, valid_private_bucket, StorageError},
    services::encrypted_pack::{EncryptedPackFrame, EncryptedPackMember},
};
use sqlx::Row;
use tor_contracts::paid_delivery::{EncryptedObjectKind, ObjectId};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EncryptedPlacementSelection {
    pub generation: i64,
    pub pack: Option<EncryptedPackFrame>,
}

impl PgEncryptedPackCatalog {
    /// Read the exact released, attached edition and its selection in one
    /// snapshot. A malformed or mismatched selected PACK is an error, never
    /// an implicit fallback to SINGLE. Callers must authorize separately.
    pub async fn selection(
        &self,
        member: &EncryptedPackMember,
        bucket: &str,
    ) -> Result<EncryptedPlacementSelection, StorageError> {
        if !valid_private_bucket(bucket)
            || member.object.kind != EncryptedObjectKind::Chapter
            || !valid_ciphertext_size(&member.object)
            || member.object.sha256_ciphertext == [0; 32]
        {
            return Err(StorageError::Invalid);
        }
        let object_bytes =
            i64::try_from(member.object.size_bytes).map_err(|_| StorageError::Invalid)?;
        let row = sqlx::query(
            "SELECT COALESCE(s.generation,0) AS generation,
                    s.pack_id::text AS selected_pack,
                    p.id::text AS pack_id,p.bucket,p.pack_bytes,p.pack_sha256,
                    f.frame_offset
             FROM chapter_versions v
             JOIN storage_objects o ON o.id=v.storage_object_id
             JOIN chapter_encrypted_release_events r
               ON r.chapter_id=v.chapter_id AND r.version_id=v.id AND r.storage_object_id=o.id
             JOIN chapter_reader_manifests m
               ON m.chapter_id=v.chapter_id AND m.version_id=v.id
               AND m.storage_object_id=o.id AND m.content_sha256=v.content_sha256
             LEFT JOIN encrypted_edition_placement_selection s
               ON s.chapter_id=v.chapter_id AND s.version_id=v.id AND s.object_id=o.id
             LEFT JOIN encrypted_storage_pack_members f
               ON f.pack_id=s.pack_id AND f.chapter_id=v.chapter_id AND f.version_id=v.id
               AND f.object_id=o.id AND f.frame_bytes=o.size_bytes
               AND f.ciphertext_sha256=o.sha256_ciphertext
             LEFT JOIN encrypted_storage_packs p ON p.id=f.pack_id AND p.bucket=o.bucket
             WHERE v.chapter_id=$1 AND v.id=$2 AND o.id=$3::uuid
               AND o.bucket=$4 AND o.size_bytes=$5 AND o.sha256_ciphertext=$6
               AND v.body_markdown IS NULL AND o.state='attached'
               AND o.object_kind='chapter' AND o.codec='gzip'
               AND o.verified_at IS NOT NULL AND o.attached_at IS NOT NULL
               AND o.plaintext_sha256=v.content_sha256",
        )
        .bind(member.pinned.chapter_id.get())
        .bind(member.pinned.version_id.get())
        .bind(member.object.object_id.as_str())
        .bind(bucket)
        .bind(object_bytes)
        .bind(member.object.sha256_ciphertext.as_slice())
        .fetch_optional(&self.pool)
        .await
        .map_err(map_error)?
        .ok_or(StorageError::Conflict)?;
        let generation: i64 = row.try_get("generation").map_err(map_error)?;
        let selected: Option<String> = row.try_get("selected_pack").map_err(map_error)?;
        let pack = if let Some(selected) = selected {
            let id: String = row.try_get("pack_id").map_err(map_error)?;
            if id != selected || generation <= 0 {
                return Err(StorageError::Conflict);
            }
            let pack_id = ObjectId::parse(&id).map_err(|_| StorageError::Corrupt)?;
            let pack_bucket: String = row.try_get("bucket").map_err(map_error)?;
            let size: i64 = row.try_get("pack_bytes").map_err(map_error)?;
            let sha: Vec<u8> = row.try_get("pack_sha256").map_err(map_error)?;
            let offset: i64 = row.try_get("frame_offset").map_err(map_error)?;
            Some(EncryptedPackFrame::from_catalog(
                pack_id,
                pack_bucket,
                size.try_into().map_err(|_| StorageError::Corrupt)?,
                sha.try_into().map_err(|_| StorageError::Corrupt)?,
                member.clone(),
                offset.try_into().map_err(|_| StorageError::Corrupt)?,
            )?)
        } else {
            None
        };
        Ok(EncryptedPlacementSelection { generation, pack })
    }

    /// Select a committed candidate, or restore the canonical SINGLE.
    /// This changes only the inert selector. A live operator must first
    /// reprove remote bytes and supply independently reviewed activation.
    /// No I/O inside the CAS; the generation prevents stale/ABA selection.
    pub async fn compare_and_select(
        &self,
        member: &EncryptedPackMember,
        bucket: &str,
        expected_generation: i64,
        pack: Option<&ObjectId>,
    ) -> Result<bool, StorageError> {
        let current = self.selection(member, bucket).await?;
        if expected_generation != current.generation {
            return Ok(false);
        }
        if current.pack.as_ref().map(|frame| frame.target().id()) == pack {
            return Ok(false);
        }
        let next = expected_generation
            .checked_add(1)
            .ok_or(StorageError::Invalid)?;
        let changed = if expected_generation == 0 {
            sqlx::query(
                "INSERT INTO encrypted_edition_placement_selection
                     (chapter_id,version_id,object_id,generation,pack_id)
                 VALUES($1,$2,$3::uuid,$4,$5::uuid)
                 ON CONFLICT(chapter_id,version_id) DO NOTHING",
            )
            .bind(member.pinned.chapter_id.get())
            .bind(member.pinned.version_id.get())
            .bind(member.object.object_id.as_str())
            .bind(next)
            .bind(pack.map(ObjectId::as_str))
            .execute(&self.pool)
            .await
        } else {
            sqlx::query(
                "UPDATE encrypted_edition_placement_selection
                 SET generation=$4,pack_id=$5::uuid,changed_at=clock_timestamp()
                 WHERE chapter_id=$1 AND version_id=$2 AND object_id=$3::uuid
                   AND generation=$6",
            )
            .bind(member.pinned.chapter_id.get())
            .bind(member.pinned.version_id.get())
            .bind(member.object.object_id.as_str())
            .bind(next)
            .bind(pack.map(ObjectId::as_str))
            .bind(expected_generation)
            .execute(&self.pool)
            .await
        }
        .map_err(map_error)?;
        Ok(changed.rows_affected() == 1)
    }
}
