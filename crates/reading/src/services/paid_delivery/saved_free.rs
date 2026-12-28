//! DROP-U1b / C-08: actor-owned saved FREE ciphertext, independent of tariff.
//! No public route, paid entitlement or browser-supplied object key.
use super::{current_free::validate_encrypted_free, grant_expiry, verify_granted_content};
use async_trait::async_trait;
use time::OffsetDateTime;
use tor_contracts::paid_delivery::{
    ChapterVersionRef, DeliveryError, EncryptedObjectRef, GrantedContent, PositiveId,
    PrivateObjectDeliveryPort, DEFAULT_SIGNED_GET_TTL,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SavedEncryptedFreeRef {
    pub actor: PositiveId,
    pub pinned: ChapterVersionRef,
    pub encrypted: EncryptedObjectRef,
    pub plaintext_sha256: [u8; 32],
}

#[async_trait]
pub trait SavedEncryptedFreePort: Send + Sync {
    async fn saved_encrypted_free(
        &self,
        pinned: ChapterVersionRef,
        session_digest: &[u8; 32],
    ) -> Result<Option<SavedEncryptedFreeRef>, DeliveryError>;
}

#[derive(Debug)]
pub struct SavedEncryptedFreeGrant {
    pub pinned: ChapterVersionRef,
    pub plaintext_sha256: [u8; 32],
    pub expires_at: String,
    pub content: GrantedContent,
}

/// The exact version must be pinned by the live authenticated actor. The
/// trusted session digest, not a browser-supplied user id, determines ownership.
/// Recheck pin, session, age, moderation and object after provider I/O.
pub async fn issue_saved_encrypted_free_grant(
    authority: &dyn SavedEncryptedFreePort,
    storage: &dyn PrivateObjectDeliveryPort,
    pinned: ChapterVersionRef,
    session_digest: &[u8; 32],
) -> Result<SavedEncryptedFreeGrant, DeliveryError> {
    let initial = authority
        .saved_encrypted_free(pinned, session_digest)
        .await?
        .ok_or(DeliveryError::Hidden)?;
    if initial.pinned != pinned {
        return Err(DeliveryError::Conflict);
    }
    validate_encrypted_free(&initial.encrypted, &initial.plaintext_sha256)?;
    let issued_at = OffsetDateTime::now_utc();
    let content = storage
        .grant_verified_object(&initial.encrypted, DEFAULT_SIGNED_GET_TTL)
        .await?;
    verify_granted_content(&initial.encrypted, &content)?;
    match authority
        .saved_encrypted_free(pinned, session_digest)
        .await?
    {
        None => return Err(DeliveryError::Hidden),
        Some(current) if current != initial => return Err(DeliveryError::Conflict),
        Some(_) => {}
    }
    Ok(SavedEncryptedFreeGrant {
        pinned,
        plaintext_sha256: initial.plaintext_sha256,
        expires_at: grant_expiry(issued_at)?,
        content,
    })
}
