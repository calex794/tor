//! C: verified server-side text for an independently D-authorized paid edition.
//! No route, direct exposure fact or administrator authority is created here.
mod asset;
use super::{current_free::validate_encrypted_free, denied, verified_source::validate_body};
pub use asset::read_paid_encrypted_asset_source;
use tor_contracts::paid_delivery::{
    Actor, ChapterVersionPort, ChapterVersionRef, DeliveryError, EncryptedObjectRef,
    EntitlementDecision, EntitlementPort, PositiveId, VerifiedChapterSourcePort,
};

pub struct VerifiedPaidChapter {
    pub pinned: ChapterVersionRef,
    pub plaintext_sha256: [u8; 32],
    pub text: String,
}

async fn resolve(
    entitlement: &dyn EntitlementPort,
    versions: &dyn ChapterVersionPort,
    actor: Actor,
    chapter: PositiveId,
    purchase: Option<PositiveId>,
) -> Result<(ChapterVersionRef, EncryptedObjectRef), DeliveryError> {
    let pinned = match entitlement
        .resolve_entitlement(actor, chapter, purchase)
        .await?
    {
        EntitlementDecision::Allowed { pinned } => pinned,
        EntitlementDecision::Denied { reason } => return Err(denied(reason)),
    };
    if pinned.chapter_id != chapter {
        return Err(DeliveryError::Conflict);
    }
    let encrypted = versions
        .encrypted_chapter(pinned)
        .await?
        .ok_or(DeliveryError::Conflict)?;
    Ok((pinned, encrypted))
}

// Existing immutable AAD carries the plaintext digest. G independently
// proves the complete canonical AAD and exact release/manifest registry row;
// no browser hash, version or physical locator is accepted here.
fn digest(
    pinned: ChapterVersionRef,
    encrypted: &EncryptedObjectRef,
) -> Result<[u8; 32], DeliveryError> {
    let prefix = format!(
        "tor.encrypted.chapter.v1\n{}\n{}\n{}\n",
        pinned.chapter_id.get(),
        pinned.version_id.get(),
        encrypted.object.object_id.as_str()
    );
    let aad = std::str::from_utf8(&encrypted.aad).map_err(|_| DeliveryError::Unavailable)?;
    let hash = aad
        .strip_prefix(&prefix)
        .and_then(|rest| rest.strip_suffix('\n'))
        .filter(|hash| {
            hash.len() == 64
                && hash
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
        .ok_or(DeliveryError::Unavailable)?;
    let plaintext_sha256: [u8; 32] = hex::decode(hash)
        .map_err(|_| DeliveryError::Unavailable)?
        .try_into()
        .map_err(|_| DeliveryError::Unavailable)?;
    validate_encrypted_free(encrypted, &plaintext_sha256)?;
    Ok(plaintext_sha256)
}

/// Trusted caller supplies a live actor and the same D direct or Layer
/// authority used by the existing signed grant. C repeats both D and B
/// after G's bounded verified read. HTTP must independently recheck the
/// session and commit any first-direct-exposure before releasing the text.
pub async fn read_paid_encrypted_chapter_source(
    entitlement: &dyn EntitlementPort,
    versions: &dyn ChapterVersionPort,
    storage: &dyn VerifiedChapterSourcePort,
    actor: Actor,
    chapter: PositiveId,
    purchase: Option<PositiveId>,
) -> Result<VerifiedPaidChapter, DeliveryError> {
    let initial = resolve(entitlement, versions, actor, chapter, purchase).await?;
    let (pinned, encrypted) = &initial;
    let plaintext_sha256 = digest(*pinned, encrypted)?;
    let text = storage
        .read_verified_chapter(*pinned, encrypted, &plaintext_sha256)
        .await?;
    validate_body(&text, &plaintext_sha256)?;
    if resolve(entitlement, versions, actor, chapter, purchase).await? != initial {
        return Err(DeliveryError::Conflict);
    }
    Ok(VerifiedPaidChapter {
        pinned: *pinned,
        plaintext_sha256,
        text,
    })
}
