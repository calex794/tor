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
    VerifiedAssetSource, VerifiedAssetSourcePort, VerifiedChapterSourcePort, DEFAULT_SIGNED_GET_TTL,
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
    same_origin_source: bool,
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
            if (r.access == CurrentFreeAccess::Restricted && !same_origin_source)
                || (r.access != CurrentFreeAccess::Open && digest.is_none())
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

/// Verified source for same-origin callers, never a bearer capability.
/// A restricted current read still requires a live authorized session.
/// The caller must enforce admission and I/O budgets before invoking this.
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
        || !(32..=8 * 1024 * 1024 + 16).contains(&encrypted.object.size_bytes)
    {
        return Err(DeliveryError::Unavailable);
    }
    let source = storage
        .read_verified_asset(pinned, body_id, &encrypted)
        .await?;
    let hash: [u8; 32] = Sha256::digest(&source.bytes).into();
    let expected_aad = format!(
        "tor.encrypted.asset.v1\n{}\n{}\n{}\n{}\n",
        pinned.chapter_id.get(),
        pinned.version_id.get(),
        asset_id.as_str(),
        hex::encode(hash),
    );
    if !matches!(source.mime, "image/png" | "image/jpeg" | "image/webp")
        || !(16..=8 * 1024 * 1024).contains(&source.bytes.len())
        || source.bytes.len() as u64 + 16 != encrypted.object.size_bytes
        || encrypted.aad != expected_aad.as_bytes()
    {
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
    Ok(source)
}

/// Verified same-origin body of the exact current or saved encrypted edition.
/// This is separate from bearer grants and the body-only SEO/reader source.
/// A caller must enforce its own request and I/O budget; this function does
/// not mount a route, issue an open intent, or record a historical pin.
pub async fn read_free_edition_chapter_source(
    authority: &dyn AssetBearingFreePort,
    storage: &dyn VerifiedChapterSourcePort,
    pinned: ChapterVersionRef,
    access: FreeAssetAccess<'_>,
) -> Result<String, DeliveryError> {
    let initial = resolve(authority, pinned, access, true).await?;
    let (encrypted, expected_sha) = initial.body();
    let body = storage
        .read_verified_chapter(pinned, encrypted, expected_sha)
        .await?;
    let hash: [u8; 32] = Sha256::digest(body.as_bytes()).into();
    if body.is_empty()
        || body.len() > 200_000
        || body.contains('\0')
        || body.chars().count() > 50_000
        || &hash != expected_sha
    {
        return Err(DeliveryError::Unavailable);
    }
    if resolve(authority, pinned, access, true).await? != initial {
        return Err(DeliveryError::Conflict);
    }
    Ok(body)
}
