//! C authorizes server-side full reading of the exact current encrypted
//! FREE edition. Unlike direct S3 grants, restricted full reading is allowed
//! here for a live authorized session. No guest excerpt or SEO policy bypass.
use super::{
    current_free::validate_encrypted_free, CurrentEncryptedFreePort, CurrentFreeAccess,
};
use sha2::{Digest, Sha256};
use tor_contracts::paid_delivery::{
    ChapterVersionRef, DeliveryError, VerifiedChapterSourcePort,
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
    let hash: [u8; 32] = Sha256::digest(body.as_bytes()).into();
    if body.is_empty()
        || body.len() > 200_000
        || body.contains('\0')
        || body.chars().count() > 50_000
        || hash != initial.plaintext_sha256
    {
        return Err(DeliveryError::Unavailable);
    }
    match authority
        .current_encrypted_free(pinned.chapter_id, session_digest)
        .await?
    {
        None => Ok(None),
        Some(current) if current != initial => Err(DeliveryError::Conflict),
        Some(_) => Ok(Some(body)),
    }
}
