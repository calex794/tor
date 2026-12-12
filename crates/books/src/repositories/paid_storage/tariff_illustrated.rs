//! DROP-U2c3c1: owner-scoped coherent body and immutable image snapshot.
//! Shared read-only and post-I/O CAS snapshot; no reader entitlement.
use super::{tariff_candidate::inspect_tariff_candidate_mode, PgPaidStorage, TariffCandidate};
use crate::services::authoring::AuthorError;
use sqlx::{Postgres, Row, Transaction};
use tor_contracts::paid_delivery::{
    ChapterVersionRef, ContentCodec, EncryptedObjectKind, EncryptedObjectRef, ObjectId, ObjectRef,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TariffAssetSnapshot {
    pub ordinal: i16,
    pub media_type: String,
    pub plaintext_sha256: [u8; 32],
    pub encrypted: EncryptedObjectRef,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IllustratedTariffCandidate {
    pub body: TariffCandidate,
    assets: Vec<TariffAssetSnapshot>,
    receipt_assets: String,
}

impl IllustratedTariffCandidate {
    pub fn assets(&self) -> &[TariffAssetSnapshot] {
        &self.assets
    }

    pub(super) fn receipt_assets(&self) -> &str {
        &self.receipt_assets
    }
}

impl PgPaidStorage {
    /// A separate coherent snapshot for explicit verified-source checks.
    /// No receipt, price update, entitlement or public interface.
    pub async fn inspect_owned_illustrated_tariff_candidate(
        &self,
        actor: i64,
        book: i64,
        pinned: ChapterVersionRef,
    ) -> Result<Option<IllustratedTariffCandidate>, AuthorError> {
        let mut tx = self.pool.begin().await.map_err(unavailable)?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
            .execute(&mut *tx)
            .await
            .map_err(unavailable)?;
        let result = inspect_illustrated(&mut tx, actor, book, pinned).await?;
        tx.commit().await.map_err(unavailable)?;
        Ok(result)
    }
}

pub(super) async fn inspect_illustrated(
    tx: &mut Transaction<'_, Postgres>,
    actor: i64,
    book: i64,
    pinned: ChapterVersionRef,
) -> Result<Option<IllustratedTariffCandidate>, AuthorError> {
    let Some(body) = inspect_tariff_candidate_mode(&mut **tx, actor, book, pinned, true).await?
    else {
        return Ok(None);
    };
    let rows = sqlx::query(
        "SELECT a.ordinal,a.media_type,a.storage_object_id::text AS object_id,
                o.plaintext_sha256,o.sha256_ciphertext,o.size_bytes,
                o.object_nonce,o.object_aad,o.kek_id,
                COALESCE(o.state='attached' AND o.object_kind='chapter_asset'
                   AND o.codec='none' AND o.verified_at IS NOT NULL
                   AND o.attached_at IS NOT NULL AND o.bucket=b.bucket
                   AND o.object_key='private/chapter-assets/' || o.id::text || '.enc'
                   AND o.object_aad=convert_to(
                      'tor.encrypted.asset.v1' || E'\\n' ||
                      a.chapter_id::text || E'\\n' || a.version_id::text || E'\\n' ||
                      o.id::text || E'\\n' || encode(o.plaintext_sha256,'hex') || E'\\n',
                      'UTF8'),false) AS valid
         FROM chapter_version_assets a
         JOIN storage_objects b ON b.id=$3::uuid
         LEFT JOIN storage_objects o ON o.id=a.storage_object_id
         WHERE a.chapter_id=$1 AND a.version_id=$2
         ORDER BY a.ordinal LIMIT 65",
    )
    .bind(pinned.chapter_id.get())
    .bind(pinned.version_id.get())
    .bind(body.object_id.as_str())
    .fetch_all(&mut **tx)
    .await
    .map_err(unavailable)?;
    if !(1..=64).contains(&rows.len()) {
        return Err(AuthorError::Conflict);
    }
    let assets = rows
        .into_iter()
        .map(decode_asset)
        .collect::<Result<Vec<_>, _>>()?;
    let receipt_assets: Option<String> =
        sqlx::query_scalar("SELECT chapter_tariff_asset_snapshot($1,$2)::text")
            .bind(pinned.chapter_id.get())
            .bind(pinned.version_id.get())
            .fetch_one(&mut **tx)
            .await
            .map_err(unavailable)?;
    let receipt_assets = receipt_assets.ok_or(AuthorError::Conflict)?;
    Ok(Some(IllustratedTariffCandidate {
        body,
        assets,
        receipt_assets,
    }))
}

fn unavailable(_: sqlx::Error) -> AuthorError {
    AuthorError::Unavailable
}

fn decode_asset(row: sqlx::postgres::PgRow) -> Result<TariffAssetSnapshot, AuthorError> {
    let ordinal: i16 = row.try_get("ordinal").map_err(unavailable)?;
    let media_type: String = row.try_get("media_type").map_err(unavailable)?;
    if !row.try_get::<bool, _>("valid").map_err(unavailable)?
        || !(1..=64).contains(&ordinal)
        || !matches!(
            media_type.as_str(),
            "image/png" | "image/jpeg" | "image/webp"
        )
    {
        return Err(AuthorError::Conflict);
    }
    let id: String = row.try_get("object_id").map_err(unavailable)?;
    let size: i64 = row.try_get("size_bytes").map_err(unavailable)?;
    let plain: Vec<u8> = row.try_get("plaintext_sha256").map_err(unavailable)?;
    let cipher: Vec<u8> = row.try_get("sha256_ciphertext").map_err(unavailable)?;
    let nonce: Vec<u8> = row.try_get("object_nonce").map_err(unavailable)?;
    let plaintext_sha256: [u8; 32] = plain.try_into().map_err(|_| AuthorError::Unavailable)?;
    if !(32..=8 * 1024 * 1024 + 16).contains(&size) || plaintext_sha256 == [0; 32] {
        return Err(AuthorError::Conflict);
    }
    let object = ObjectRef::new(
        ObjectId::parse(&id).map_err(|_| AuthorError::Unavailable)?,
        EncryptedObjectKind::ChapterAsset,
        cipher.try_into().map_err(|_| AuthorError::Unavailable)?,
        size.try_into().map_err(|_| AuthorError::Unavailable)?,
    )
    .map_err(|_| AuthorError::Unavailable)?;
    Ok(TariffAssetSnapshot {
        ordinal,
        media_type,
        plaintext_sha256,
        encrypted: EncryptedObjectRef {
            object,
            nonce: nonce.try_into().map_err(|_| AuthorError::Unavailable)?,
            aad: row.try_get("object_aad").map_err(unavailable)?,
            wrapped_key_id: row.try_get("kek_id").map_err(unavailable)?,
            codec: ContentCodec::None,
        },
    })
}
