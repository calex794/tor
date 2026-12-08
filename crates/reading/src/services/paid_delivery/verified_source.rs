//! C authorizes server-side full reading of the exact current encrypted
//! FREE edition. Unlike direct S3 grants, restricted full reading is allowed
//! here for a live authorized session. No guest excerpt or SEO policy bypass.
use super::{
    current_free::validate_encrypted_free, AssetBearingFreePort, CurrentEncryptedFreePort,
    CurrentEncryptedFreeRef, CurrentFreeAccess,
};
use async_trait::async_trait;
use sha2::{Digest, Sha256};
use tor_contracts::paid_delivery::{
    ChapterVersionRef, DeliveryError, PositiveId, VerifiedChapterSourcePort,
};

/// For trusted same-origin/SSR callers only. No HTTP route or cache is
/// created here. Caller must apply its independent SEO/preview policy and
/// a bounded I/O budget. Never use a digest supplied by a browser.
pub async fn read_current_encrypted_free_source(
    authority: &dyn CurrentEncryptedFreePort,
    storage: &dyn VerifiedChapterSourcePort,
    pinned: ChapterVersionRef,
    session_digest: Option<&[u8; 32]>,
) -> Result<Option<String>, DeliveryError> {
    let Some(initial) = authority
        .current_encrypted_free(pinned.chapter_id, session_digest)
        .await?
    else {
        return Ok(None);
    };
    if initial.pinned != pinned {
        return Err(DeliveryError::Conflict);
    }
    if initial.access != CurrentFreeAccess::Open && session_digest.is_none() {
        return Err(DeliveryError::Denied);
    }
    validate_encrypted_free(&initial.encrypted, &initial.plaintext_sha256)?;
    if initial.chapter_revision < 0 || initial.policy_revision < 0 {
        return Err(DeliveryError::Unavailable);
    }
    let body = storage
        .read_verified_chapter(pinned, &initial.encrypted, &initial.plaintext_sha256)
        .await?;
    validate_body(&body, &initial.plaintext_sha256)?;
    match authority
        .current_encrypted_free(pinned.chapter_id, session_digest)
        .await?
    {
        None => Ok(None),
        Some(current) if current != initial => Err(DeliveryError::Conflict),
        Some(_) => Ok(Some(body)),
    }
}

// Private adapter, used only for the verified same-origin source. Never
// export it to the bearer-grant or anonymous SEO interfaces.
struct AssetBodyAuthority<'a>(&'a dyn AssetBearingFreePort);

#[async_trait]
impl CurrentEncryptedFreePort for AssetBodyAuthority<'_> {
    async fn current_encrypted_free(
        &self,
        chapter: PositiveId,
        digest: Option<&[u8; 32]>,
    ) -> Result<Option<CurrentEncryptedFreeRef>, DeliveryError> {
        self.0.current_with_assets(chapter, digest).await
    }
}

pub async fn read_current_encrypted_free_asset_body(
    authority: &dyn AssetBearingFreePort,
    storage: &dyn VerifiedChapterSourcePort,
    pinned: ChapterVersionRef,
    digest: Option<&[u8; 32]>,
) -> Result<Option<String>, DeliveryError> {
    read_current_encrypted_free_source(&AssetBodyAuthority(authority), storage, pinned, digest)
        .await
}

pub(super) fn validate_body(body: &str, expected: &[u8; 32]) -> Result<(), DeliveryError> {
    let hash: [u8; 32] = Sha256::digest(body.as_bytes()).into();
    if body.is_empty()
        || body.len() > 200_000
        || body.contains('\0')
        || body.chars().count() > 50_000
        || &hash != expected
    {
        return Err(DeliveryError::Unavailable);
    }
    Ok(())
}

/// Read a historical illustrated FREE edition only via the live actor's exact
/// saved pin. Absence before I/O permits legacy lookup; lost authority after
/// selection is terminal. This operation never records a new open or pin.
pub async fn read_saved_encrypted_free_asset_body(
    authority: &dyn AssetBearingFreePort,
    storage: &dyn VerifiedChapterSourcePort,
    pinned: ChapterVersionRef,
    digest: &[u8; 32],
) -> Result<Option<(String, [u8; 32])>, DeliveryError> {
    let Some(initial) = authority.saved_with_assets(pinned, digest).await? else {
        return Ok(None);
    };
    if initial.pinned != pinned {
        return Err(DeliveryError::Conflict);
    }
    validate_encrypted_free(&initial.encrypted, &initial.plaintext_sha256)?;
    let body = storage
        .read_verified_chapter(pinned, &initial.encrypted, &initial.plaintext_sha256)
        .await?;
    validate_body(&body, &initial.plaintext_sha256)?;
    match authority.saved_with_assets(pinned, digest).await? {
        None => Err(DeliveryError::Hidden),
        Some(current) if current != initial => Err(DeliveryError::Conflict),
        Some(_) => Ok(Some((body, initial.plaintext_sha256))),
    }
}
