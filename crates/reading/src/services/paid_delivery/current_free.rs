//! DROP-U1: current FREE authority is independent of the encrypted placement.
//! This internal service never authorizes a historical purchase or mounts a route.
use super::{grant_expiry, verify_granted_content};
use async_trait::async_trait;
use time::OffsetDateTime;
use tor_contracts::paid_delivery::{
    ChapterVersionRef, ContentCodec, DeliveryError, EncryptedObjectKind, EncryptedObjectRef,
    GrantedContent, PositiveId, PrivateObjectDeliveryPort, DEFAULT_SIGNED_GET_TTL,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CurrentFreeAccess {
    Open,
    Authenticated,
    Restricted,
}

/// Exact current publication, live guest policy and attached storage identity.
/// No keys, URLs, plaintext or historical purchase authority are stored here.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CurrentEncryptedFreeRef {
    pub pinned: ChapterVersionRef,
    pub encrypted: EncryptedObjectRef,
    pub plaintext_sha256: [u8; 32],
    pub chapter_revision: i64,
    pub policy_revision: i64,
    pub access: CurrentFreeAccess,
}

#[async_trait]
pub trait CurrentEncryptedFreePort: Send + Sync {
    async fn current_encrypted_free(
        &self,
        chapter: PositiveId,
        session_digest: Option<&[u8; 32]>,
    ) -> Result<Option<CurrentEncryptedFreeRef>, DeliveryError>;
}

/// Internal result for future reader wiring; deliberately not an HTTP schema.
#[derive(Debug)]
pub struct CurrentEncryptedFreeGrant {
    pub pinned: ChapterVersionRef,
    pub plaintext_sha256: [u8; 32],
    pub expires_at: String,
    pub content: GrantedContent,
}

/// Only the live current FREE publication can obtain this direct capability.
/// Restricted full reading needs a separate same-origin path, not a bearer grant.
/// Caller must supply the server-derived session digest, never a browser digest.
/// HTTP wiring, assets, saved pins and exposure/ack accounting are separate gates.
pub async fn issue_current_encrypted_free_grant(
    authority: &dyn CurrentEncryptedFreePort,
    storage: &dyn PrivateObjectDeliveryPort,
    chapter: PositiveId,
    session_digest: Option<&[u8; 32]>,
) -> Result<CurrentEncryptedFreeGrant, DeliveryError> {
    let initial = authority
        .current_encrypted_free(chapter, session_digest)
        .await?
        .ok_or(DeliveryError::Hidden)?;
    if initial.access == CurrentFreeAccess::Restricted
        || (initial.access == CurrentFreeAccess::Authenticated && session_digest.is_none())
    {
        return Err(DeliveryError::Denied);
    }
    if initial.pinned.chapter_id != chapter {
        return Err(DeliveryError::Conflict);
    }
    validate_encrypted_free(&initial.encrypted, &initial.plaintext_sha256)?;
    if initial.chapter_revision < 0 || initial.policy_revision < 0 {
        return Err(DeliveryError::Unavailable);
    }

    let issued_at = OffsetDateTime::now_utc();
    let content = storage
        .grant_verified_object(&initial.encrypted, DEFAULT_SIGNED_GET_TTL)
        .await?;
    verify_granted_content(&initial.encrypted, &content)?;
    // Recheck the whole identity, not just the current tariff, after G I/O.
    match authority
        .current_encrypted_free(chapter, session_digest)
        .await?
    {
        None => return Err(DeliveryError::Hidden),
        Some(current) if current != initial => return Err(DeliveryError::Conflict),
        Some(_) => {}
    }
    Ok(CurrentEncryptedFreeGrant {
        pinned: initial.pinned,
        plaintext_sha256: initial.plaintext_sha256,
        expires_at: grant_expiry(issued_at)?,
        content,
    })
}

pub(super) fn validate_encrypted_free(
    encrypted: &EncryptedObjectRef,
    plaintext_sha256: &[u8; 32],
) -> Result<(), DeliveryError> {
    if encrypted.object.kind != EncryptedObjectKind::Chapter
        || encrypted.codec != ContentCodec::Gzip
        || encrypted.wrapped_key_id.is_empty()
        || encrypted.aad.is_empty()
        || encrypted.object.size_bytes > 16 * 1024 * 1024
        || *plaintext_sha256 == [0; 32]
    {
        return Err(DeliveryError::Unavailable);
    }
    Ok(())
}
