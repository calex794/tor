//! C: same-origin raster bytes for direct purchase or current paid Layer.
//! D chooses the edition; the client version is only a freshness expectation.
use super::{digest, resolve};
use sha2::{Digest, Sha256};
use tor_contracts::paid_delivery::{
    Actor, ChapterVersionPort, ChapterVersionRef, ContentCodec, DeliveryError, EncryptedObjectKind,
    EntitlementPort, FreeEditionAssetPort, ObjectId, PositiveId, VerifiedAssetSource,
    VerifiedAssetSourcePort,
};

/// Reuse B/G's exact immutable body-bound image verification. The physical
/// ports historically say FREE but do not grant rights or select a tariff.
/// Never substitute the weaker legacy signer if verification fails.
pub async fn read_paid_encrypted_asset_source(
    ports: (
        &dyn EntitlementPort,
        &dyn ChapterVersionPort,
        &dyn FreeEditionAssetPort,
        &dyn VerifiedAssetSourcePort,
    ),
    actor: Actor,
    expected: ChapterVersionRef,
    purchase: Option<PositiveId>,
    asset: &ObjectId,
) -> Result<(VerifiedAssetSource, [u8; 32]), DeliveryError> {
    let (entitlement, versions, assets, storage) = ports;
    let initial = resolve(entitlement, versions, actor, expected.chapter_id, purchase).await?;
    if initial.0 != expected {
        return Err(DeliveryError::Conflict);
    }
    digest(initial.0, &initial.1)?;
    let body = &initial.1.object.object_id;
    let encrypted = assets
        .encrypted_free_edition_asset(expected, body, asset)
        .await?
        .ok_or(DeliveryError::Hidden)?;
    if encrypted.object.object_id != *asset
        || encrypted.object.kind != EncryptedObjectKind::ChapterAsset
        || encrypted.codec != ContentCodec::None
        || encrypted.wrapped_key_id.is_empty()
        || encrypted.aad.is_empty()
        || !(32..=8 * 1024 * 1024 + 16).contains(&encrypted.object.size_bytes)
    {
        return Err(DeliveryError::Unavailable);
    }
    let image = storage
        .read_verified_free_edition_asset(expected, body, &encrypted)
        .await?;
    if !(16..=8 * 1024 * 1024).contains(&image.bytes.len())
        || image.bytes.len() as u64 + 16 != encrypted.object.size_bytes
        || !matches!(image.media_type, "image/png" | "image/jpeg" | "image/webp")
    {
        return Err(DeliveryError::Unavailable);
    }
    // C independently binds the returned bytes to the immutable image AAD.
    let hash: [u8; 32] = Sha256::digest(&image.bytes).into();
    let expected_aad = format!(
        "tor.encrypted.asset.v1\n{}\n{}\n{}\n{}\n",
        expected.chapter_id.get(),
        expected.version_id.get(),
        asset.as_str(),
        hex::encode(hash),
    );
    if encrypted.aad != expected_aad.as_bytes() {
        return Err(DeliveryError::Unavailable);
    }
    if assets
        .encrypted_free_edition_asset(expected, body, asset)
        .await?
        .as_ref()
        != Some(&encrypted)
        || resolve(entitlement, versions, actor, expected.chapter_id, purchase).await? != initial
    {
        return Err(DeliveryError::Conflict);
    }
    Ok((image, hash))
}
