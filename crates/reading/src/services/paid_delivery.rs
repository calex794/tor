//! C-06 / S3-18: private paid chapter grant orchestration.
//!
//! D authorizes exactly one historical version; B resolves that version,
//! and G signs only the matching attached ciphertext object. No plaintext,
//! keys, signed URLs or permission decisions are cached or logged here.
//! This service is NOT wired to an HTTP route until CSRF, Origin, rate
//! limiting, private S3 and the protected browser are verified end-to-end.
mod assets;
mod current_free;
mod free_assets;
mod paid_source;
mod saved_free;
mod verified_source;
pub use assets::{issue_paid_admin_asset_grant, issue_paid_asset_grant};
pub use current_free::{
    issue_current_encrypted_free_grant, CurrentEncryptedFreeGrant, CurrentEncryptedFreePort,
    CurrentEncryptedFreeRef, CurrentFreeAccess,
};
pub use free_assets::{
    issue_free_edition_asset_grant, read_free_edition_asset_source, AssetBearingFreePort,
    FreeAssetAccess,
};
pub use paid_source::{
    read_paid_encrypted_asset_source, read_paid_encrypted_chapter_source, VerifiedPaidChapter,
};
pub use saved_free::{
    issue_saved_encrypted_free_grant, SavedEncryptedFreeGrant, SavedEncryptedFreePort,
    SavedEncryptedFreeRef,
};
pub use verified_source::{
    read_current_encrypted_free_asset_body, read_current_encrypted_free_source,
    read_saved_encrypted_free_asset_body,
};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use time::{format_description::well_known::Rfc3339, Duration, OffsetDateTime};
use tor_contracts::paid_delivery::{
    Actor, ChapterVersionPort, ContentCodec, DeliveryError, DeliveryGrant, DenialReason,
    EncryptedObjectKind, EntitlementDecision, EntitlementPort, GrantedContent, PositiveId,
    PrivateObjectDeliveryPort, DEFAULT_SIGNED_GET_TTL,
};

// Preserve the existing whole-second UTC wire format, rounding expiry down.
// An unrepresentable date fails closed rather than extending a signed URL.
fn grant_expiry(issued_at: OffsetDateTime) -> Result<String, DeliveryError> {
    let ttl =
        i64::try_from(DEFAULT_SIGNED_GET_TTL.as_secs()).map_err(|_| DeliveryError::Unavailable)?;
    issued_at
        .checked_add(Duration::seconds(ttl))
        .ok_or(DeliveryError::Unavailable)?
        .replace_nanosecond(0)
        .map_err(|_| DeliveryError::Unavailable)?
        .format(&Rfc3339)
        .map_err(|_| DeliveryError::Unavailable)
}

fn denied(reason: DenialReason) -> DeliveryError {
    match reason {
        DenialReason::Hidden => DeliveryError::Hidden,
        DenialReason::Unknown => DeliveryError::Unavailable,
        DenialReason::NotPurchased | DenialReason::Refunded | DenialReason::Locked => {
            DeliveryError::Denied
        }
    }
}

/// Only a server-authenticated actor and optional owned purchase identity
/// reach this service. Neither a version ID nor an object key can be supplied
/// by the HTTP body. Both the initial and final D resolutions must agree.
pub async fn issue_paid_chapter_grant(
    entitlement: &dyn EntitlementPort,
    versions: &dyn ChapterVersionPort,
    storage: &dyn PrivateObjectDeliveryPort,
    actor: Actor,
    chapter_id: PositiveId,
    purchase_id: Option<PositiveId>,
) -> Result<DeliveryGrant, DeliveryError> {
    let pinned = match entitlement
        .resolve_entitlement(actor, chapter_id, purchase_id)
        .await?
    {
        EntitlementDecision::Allowed { pinned } => pinned,
        EntitlementDecision::Denied { reason } => return Err(denied(reason)),
    };
    if pinned.chapter_id != chapter_id {
        return Err(DeliveryError::Conflict);
    }

    let encrypted = versions
        .encrypted_chapter(pinned)
        .await?
        .ok_or(DeliveryError::Conflict)?;
    if encrypted.object.kind != EncryptedObjectKind::Chapter
        || encrypted.codec != ContentCodec::Gzip
        || encrypted.wrapped_key_id.is_empty()
        || encrypted.aad.is_empty()
        || encrypted.object.size_bytes > 16 * 1024 * 1024
    {
        return Err(DeliveryError::Unavailable);
    }

    // Start the promised expiry before the signing request. This timestamp
    // cannot claim the URL lives longer than its 90s S3 presign period.
    let issued_at = OffsetDateTime::now_utc();
    let signed = storage
        .grant_verified_object(&encrypted, DEFAULT_SIGNED_GET_TTL)
        .await?;

    // Even though G is a trusted port, reject an incorrectly assembled
    // cross-language grant instead of sending a mismatched hash/nonce/AAD
    // to the browser (which would fail only after fetching ciphertext).
    verify_granted_content(&encrypted, &signed)?;

    // A refund or administrative hold may commit while B/G are queried.
    // Re-check D before returning even an already computed bearer URL/DEK.
    // The remaining transaction race is intrinsic to pre-signed URLs;
    // previously issued URLs cannot be revoked before their expiry.
    match entitlement
        .resolve_entitlement(actor, chapter_id, purchase_id)
        .await?
    {
        EntitlementDecision::Allowed {
            pinned: still_allowed,
        } if still_allowed == pinned => {}
        EntitlementDecision::Allowed { .. } => return Err(DeliveryError::Conflict),
        EntitlementDecision::Denied { reason } => return Err(denied(reason)),
    }

    let expires_at = grant_expiry(issued_at)?;
    Ok(DeliveryGrant::for_pinned_version(
        pinned,
        expires_at,
        signed,
        Vec::new(),
    ))
}

fn verify_granted_content(
    encrypted: &tor_contracts::paid_delivery::EncryptedObjectRef,
    signed: &GrantedContent,
) -> Result<(), DeliveryError> {
    let expected_hash = hex::encode(encrypted.object.sha256_ciphertext);
    if signed.object_sha256 != expected_hash
        || signed.cipher != "AES-256-GCM"
        || signed.codec != encrypted.codec.wire()
        || signed.nonce_b64u != URL_SAFE_NO_PAD.encode(encrypted.nonce)
        || signed.aad_b64u != URL_SAFE_NO_PAD.encode(&encrypted.aad)
    {
        return Err(DeliveryError::Unavailable);
    }
    Ok(())
}

#[cfg(test)]
mod expiry_tests {
    use super::*;

    #[test]
    fn expiry_keeps_whole_seconds_and_utc_across_day_boundary() {
        let issued = OffsetDateTime::parse("2026-12-31T23:59:30.999Z", &Rfc3339).unwrap();
        assert_eq!(grant_expiry(issued).unwrap(), "2027-01-01T00:01:00Z");
    }
}
