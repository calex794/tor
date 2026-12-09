//! G: record an independently read-back encrypted PACK as an inert candidate.
//! No activation, signing, GC, scheduler, entitlement or source selection.
use crate::{domain::provider::StorageError, services::encrypted_pack::VerifiedEncryptedPack};
use serde_json::json;
use sqlx::PgPool;

mod selection;
pub use selection::EncryptedPlacementSelection;

pub struct PgEncryptedPackCatalog {
    pool: PgPool,
}

fn map_error(error: sqlx::Error) -> StorageError {
    if let Some(db) = error.as_database_error() {
        if matches!(db.code().as_deref(), Some("23505" | "23514" | "23503")) {
            return StorageError::Conflict;
        }
    }
    StorageError::Unavailable
}

impl PgEncryptedPackCatalog {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    /// The caller is a trusted G offline worker. The proof must come from
    /// independent full provider GET, not a local buffer or HTTP request.
    /// No transaction spans remote I/O. The deferred SQL trigger checks the
    /// entire candidate before commit. Replay accepts only identical data.
    pub async fn record_candidate(
        &self,
        verified: &VerifiedEncryptedPack,
    ) -> Result<(), StorageError> {
        let target = verified.target();
        let frames = verified.frames();
        let count = i32::try_from(frames.len()).map_err(|_| StorageError::Invalid)?;
        let expected_count = u64::try_from(count).map_err(|_| StorageError::Invalid)?;
        let pack_bytes = i64::try_from(target.size()).map_err(|_| StorageError::Invalid)?;
        let rows: Vec<_> = frames
            .iter()
            .enumerate()
            .map(|(index, frame)| {
                let member = frame.member();
                json!({
                    "ordinal": index + 1,
                    "chapter_id": member.pinned.chapter_id.get(),
                    "version_id": member.pinned.version_id.get(),
                    "object_id": member.object.object_id.as_str(),
                    "frame_offset": frame.offset(),
                    "frame_bytes": frame.size(),
                    "sha": hex::encode(member.object.sha256_ciphertext),
                })
            })
            .collect();
        let members = serde_json::to_string(&rows).map_err(|_| StorageError::Invalid)?;
        let mut tx = self.pool.begin().await.map_err(map_error)?;
        let inserted = sqlx::query(
            "INSERT INTO encrypted_storage_packs
                 (id,bucket,object_key,pack_bytes,pack_sha256,member_count)
             VALUES($1::uuid,$2,$3,$4,$5,$6) ON CONFLICT(id) DO NOTHING",
        )
        .bind(target.id().as_str())
        .bind(target.bucket())
        .bind(target.key())
        .bind(pack_bytes)
        .bind(target.sha256().as_slice())
        .bind(count)
        .execute(&mut *tx)
        .await
        .map_err(map_error)?;
        if inserted.rows_affected() == 1 {
            let inserted_members = sqlx::query(
                "INSERT INTO encrypted_storage_pack_members
                   (pack_id,ordinal,chapter_id,version_id,object_id,
                    frame_offset,frame_bytes,ciphertext_sha256)
                 SELECT $1::uuid,r.ordinal,r.chapter_id,r.version_id,r.object_id::uuid,
                        r.frame_offset,r.frame_bytes,decode(r.sha,'hex')
                 FROM jsonb_to_recordset($2::text::jsonb) AS r(
                   ordinal integer,chapter_id bigint,version_id bigint,object_id text,
                   frame_offset bigint,frame_bytes bigint,sha text)
                 ORDER BY r.ordinal",
            )
            .bind(target.id().as_str())
            .bind(&members)
            .execute(&mut *tx)
            .await
            .map_err(map_error)?;
            if inserted_members.rows_affected() != expected_count {
                return Err(StorageError::Conflict);
            }
        } else {
            // Existing rows are immutable, and the original transaction
            // could not commit until every ordinal covered the PACK.
            let exact: bool = sqlx::query_scalar(
                "SELECT EXISTS (
                    SELECT 1 FROM encrypted_storage_packs p
                    WHERE p.id=$1::uuid AND p.bucket=$2 AND p.object_key=$3
                      AND p.pack_bytes=$4 AND p.pack_sha256=$5 AND p.member_count=$6
                      AND (SELECT jsonb_agg(jsonb_build_object(
                         'ordinal',m.ordinal,'chapter_id',m.chapter_id,
                         'version_id',m.version_id,'object_id',m.object_id::text,
                         'frame_offset',m.frame_offset,'frame_bytes',m.frame_bytes,
                         'sha',encode(m.ciphertext_sha256,'hex')) ORDER BY m.ordinal)
                         FROM encrypted_storage_pack_members m WHERE m.pack_id=p.id
                      )=$7::text::jsonb
                 )",
            )
            .bind(target.id().as_str())
            .bind(target.bucket())
            .bind(target.key())
            .bind(pack_bytes)
            .bind(target.sha256().as_slice())
            .bind(count)
            .bind(&members)
            .fetch_one(&mut *tx)
            .await
            .map_err(map_error)?;
            if !exact {
                return Err(StorageError::Conflict);
            }
        }
        tx.commit().await.map_err(map_error)
    }
}
