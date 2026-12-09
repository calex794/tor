//! DROP-U1h: exact FREE current/saved rights -> B membership -> G -> recheck.
//! No route is enabled here. Restricted current reads require same-origin
//! delivery rather than this bearer capability.
use super::{
    current_free::validate_encrypted_free, grant_expiry, verify_granted_content,
    CurrentEncryptedFreeRef, CurrentFreeAccess, SavedEncryptedFreeRef,
};
use async_trait::async_trait;
use sha2::{Digest, Sha256};
use time::OffsetDateTime;
use tor_contracts::paid_delivery::{
    AssetDeliveryGrant, ChapterVersionRef, ContentCodec, DeliveryError, EncryptedObjectKind,
    EncryptedObjectRef, FreeEditionAssetPort, ObjectId, PositiveId, PrivateObjectDeliveryPort,
    VerifiedAssetSource, VerifiedAssetSourcePort, DEFAULT_SIGNED_GET_TTL,
};

#[async_trait]
pub trait AssetBearingFreePort: Send + Sync {
    async fn current_with_assets(
        &self,
        chapter: PositiveId,
        digest: Option<&[u8; 32]>,
    ) -> Result<Option<CurrentEncryptedFreeRef>, DeliveryError>;

    async fn saved_with_assets(
        &self,
        pinned: ChapterVersionRef,
        digest: &[u8; 32],
    ) -> Result<Option<SavedEncryptedFreeRef>, DeliveryError>;
}

/// Only a server-derived session digest may be used, never a browser user id.
#[derive(Clone, Copy)]
pub enum FreeAssetAccess<'a> {
    Current(Option<&'a [u8; 32]>),
    Saved(&'a [u8; 32]),
}

#[derive(Eq, PartialEq)]
enum Authority {
    Current(CurrentEncryptedFreeRef),
    Saved(SavedEncryptedFreeRef),
}

impl Authority {
    fn body(&self) -> (&EncryptedObjectRef, &[u8; 32]) {
        match self {
            Self::Current(r) => (&r.encrypted, &r.plaintext_sha256),
            Self::Saved(r) => (&r.encrypted, &r.plaintext_sha256),
        }
    }
}

async fn resolve(
    port: &dyn AssetBearingFreePort,
    pinned: ChapterVersionRef,
    access: FreeAssetAccess<'_>,
    server_source: bool,
) -> Result<Authority, DeliveryError> {
    let authority = match access {
        FreeAssetAccess::Current(digest) => {
            let r = port
                .current_with_assets(pinned.chapter_id, digest)
                .await?
                .ok_or(DeliveryError::Hidden)?;
            if r.pinned != pinned {
                return Err(DeliveryError::Conflict);
            }
            if (r.access != CurrentFreeAccess::Open && digest.is_none())
                || (r.access == CurrentFreeAccess::Restricted && !server_source)
            {
                return Err(DeliveryError::Denied);
            }
            if r.chapter_revision < 0 || r.policy_revision < 0 {
                return Err(DeliveryError::Unavailable);
            }
            Authority::Current(r)
        }
        FreeAssetAccess::Saved(digest) => {
            let r = port
                .saved_with_assets(pinned, digest)
                .await?
                .ok_or(DeliveryError::Hidden)?;
            if r.pinned != pinned {
                return Err(DeliveryError::Conflict);
            }
            Authority::Saved(r)
        }
    };
    let (body, sha) = authority.body();
    validate_encrypted_free(body, sha)?;
    Ok(authority)
}

pub async fn issue_free_edition_asset_grant(
    authority: &dyn AssetBearingFreePort,
    assets: &dyn FreeEditionAssetPort,
    storage: &dyn PrivateObjectDeliveryPort,
    pinned: ChapterVersionRef,
    asset_id: &ObjectId,
    access: FreeAssetAccess<'_>,
) -> Result<AssetDeliveryGrant, DeliveryError> {
    let initial = resolve(authority, pinned, access, false).await?;
    let body_id = &initial.body().0.object.object_id;
    let encrypted = assets
        .encrypted_free_edition_asset(pinned, body_id, asset_id)
        .await?
        .ok_or(DeliveryError::Hidden)?;
    if encrypted.object.object_id != *asset_id
        || encrypted.object.kind != EncryptedObjectKind::ChapterAsset
        || encrypted.codec != ContentCodec::None
        || encrypted.wrapped_key_id.is_empty()
        || encrypted.aad.is_empty()
        || encrypted.object.size_bytes > 8 * 1024 * 1024 + 16
    {
        return Err(DeliveryError::Unavailable);
    }
    let issued_at = OffsetDateTime::now_utc();
    let signed = storage
        .grant_verified_free_edition_asset(pinned, body_id, &encrypted, DEFAULT_SIGNED_GET_TTL)
        .await?;
    verify_granted_content(&encrypted, &signed)?;
    if assets
        .encrypted_free_edition_asset(pinned, body_id, asset_id)
        .await?
        .as_ref()
        != Some(&encrypted)
        || resolve(authority, pinned, access, false).await? != initial
    {
        return Err(DeliveryError::Conflict);
    }
    let mut grant =
        AssetDeliveryGrant::for_pinned_asset(pinned, asset_id, grant_expiry(issued_at)?, signed);
    grant.schema = "tor.free_asset_delivery.v1";
    Ok(grant)
}

/// Trusted same-origin callers only. Restricted current access is allowed
/// only for a live session. Unlike a grant, no provider URL or key escapes.
pub async fn read_free_edition_asset_source(
    authority: &dyn AssetBearingFreePort,
    assets: &dyn FreeEditionAssetPort,
    storage: &dyn VerifiedAssetSourcePort,
    pinned: ChapterVersionRef,
    asset_id: &ObjectId,
    access: FreeAssetAccess<'_>,
) -> Result<VerifiedAssetSource, DeliveryError> {
    let initial = resolve(authority, pinned, access, true).await?;
    let body_id = &initial.body().0.object.object_id;
    let encrypted = assets
        .encrypted_free_edition_asset(pinned, body_id, asset_id)
        .await?
        .ok_or(DeliveryError::Hidden)?;
    if encrypted.object.object_id != *asset_id
        || encrypted.object.kind != EncryptedObjectKind::ChapterAsset
        || encrypted.codec != ContentCodec::None
        || encrypted.wrapped_key_id.is_empty()
        || encrypted.aad.is_empty()
        || !(32..=8 * 1024 * 1024 + 16).contains(&encrypted.object.size_bytes)
    {
        return Err(DeliveryError::Unavailable);
    }
    let image = storage
        .read_verified_free_edition_asset(pinned, body_id, &encrypted)
        .await?;
    if !(16..=8 * 1024 * 1024).contains(&image.bytes.len())
        || image.bytes.len() as u64 + 16 != encrypted.object.size_bytes
        || !matches!(image.media_type, "image/png" | "image/jpeg" | "image/webp")
    {
        return Err(DeliveryError::Unavailable);
    }
    // Verify the identity of the bytes at C's own trust boundary as well as
    // G's authenticated decrypt. A different same-sized raster cannot pass.
    let hash: [u8; 32] = Sha256::digest(&image.bytes).into();
    let expected_aad = format!(
        "tor.encrypted.asset.v1\n{}\n{}\n{}\n{}\n",
        pinned.chapter_id.get(),
        pinned.version_id.get(),
        asset_id.as_str(),
        hex::encode(hash),
    );
    if encrypted.aad != expected_aad.as_bytes() {
        return Err(DeliveryError::Unavailable);
    }
    if assets
        .encrypted_free_edition_asset(pinned, body_id, asset_id)
        .await?
        .as_ref()
        != Some(&encrypted)
        || resolve(authority, pinned, access, true).await? != initial
    {
        return Err(DeliveryError::Conflict);
    }
    Ok(image)
}
