//! S3-02: trusted, fail-closed interfaces for private paid delivery.
//! Client-supplied version IDs and S3 object keys are never entitlement facts.
use async_trait::async_trait;
use serde::Serialize;
use std::{fmt, time::Duration};

pub const DEFAULT_SIGNED_GET_TTL: Duration = Duration::from_secs(90);
pub const MAX_SIGNED_GET_TTL: Duration = Duration::from_secs(120);
pub const MIN_SIGNED_GET_TTL: Duration = Duration::from_secs(30);
pub const PAID_DELIVERY_SCHEMA: &str = "tor.paid_delivery.v1";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ContractError {
    InvalidId,
    InvalidObjectId,
    InvalidCiphertext,
    InvalidTtl,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct PositiveId(i64);

impl PositiveId {
    pub const fn new(value: i64) -> Result<Self, ContractError> {
        if value <= 0 {
            return Err(ContractError::InvalidId);
        }
        Ok(Self(value))
    }

    pub const fn get(self) -> i64 {
        self.0
    }

    pub fn wire(self) -> String {
        self.0.to_string()
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Actor {
    pub user_id: PositiveId,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ChapterVersionRef {
    pub chapter_id: PositiveId,
    pub version_id: PositiveId,
}

/// A purchase grants exactly the edition returned by the D entitlement port.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EntitlementDecision {
    Allowed { pinned: ChapterVersionRef },
    Denied { reason: DenialReason },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DenialReason {
    NotPurchased,
    Refunded,
    Locked,
    Hidden,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DeliveryError {
    Unauthenticated,
    Denied,
    Hidden,
    Conflict,
    RateLimited,
    Unavailable,
    Invalid,
}

pub fn validate_signed_get_ttl(ttl: Duration) -> Result<Duration, ContractError> {
    if !(MIN_SIGNED_GET_TTL..=MAX_SIGNED_GET_TTL).contains(&ttl) {
        return Err(ContractError::InvalidTtl);
    }
    Ok(ttl)
}

/// Canonical lowercase hyphenated UUID; never a browser-controlled path.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct ObjectId(String);

impl ObjectId {
    pub fn parse(raw: &str) -> Result<Self, ContractError> {
        let bytes = raw.as_bytes();
        if bytes.len() != 36 {
            return Err(ContractError::InvalidObjectId);
        }
        for (index, byte) in bytes.iter().enumerate() {
            if [8, 13, 18, 23].contains(&index) {
                if *byte != b'-' {
                    return Err(ContractError::InvalidObjectId);
                }
            } else if !byte.is_ascii_digit() && !(b'a'..=b'f').contains(byte) {
                return Err(ContractError::InvalidObjectId);
            }
        }
        Ok(Self(raw.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EncryptedObjectKind {
    Chapter,
    ChapterAsset,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ContentCodec {
    Gzip,
    None,
}

impl ContentCodec {
    pub const fn wire(self) -> &'static str {
        match self {
            Self::Gzip => "gzip",
            Self::None => "none",
        }
    }
}

/// Immutable registry reference. Secrets and plaintext are not stored here.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ObjectRef {
    pub object_id: ObjectId,
    pub kind: EncryptedObjectKind,
    pub sha256_ciphertext: [u8; 32],
    pub size_bytes: u64,
}

impl ObjectRef {
    pub fn new(
        object_id: ObjectId,
        kind: EncryptedObjectKind,
        sha256_ciphertext: [u8; 32],
        size_bytes: u64,
    ) -> Result<Self, ContractError> {
        // A GCM authentication tag alone is 16 bytes; never sign an empty
        // pending registry record or an uninitialized all-zero digest.
        if size_bytes < 17 || sha256_ciphertext == [0; 32] {
            return Err(ContractError::InvalidCiphertext);
        }
        Ok(Self {
            object_id,
            kind,
            sha256_ciphertext,
            size_bytes,
        })
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EncryptedObjectRef {
    pub object: ObjectRef,
    pub nonce: [u8; 12],
    pub aad: Vec<u8>,
    pub wrapped_key_id: String,
    pub codec: ContentCodec,
}

/// Signed URL and scoped DEK must not appear in Debug/trace logs.
#[derive(Clone, Eq, PartialEq, Serialize)]
#[serde(transparent)]
pub struct SecretValue(String);

impl SecretValue {
    pub fn new(value: String) -> Result<Self, ContractError> {
        if value.is_empty() || value.len() > 4096 {
            return Err(ContractError::InvalidCiphertext);
        }
        Ok(Self(value))
    }
}

impl fmt::Debug for SecretValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("[REDACTED]")
    }
}

#[derive(Debug, Serialize)]
pub struct GrantedContent {
    pub ciphertext_url: SecretValue,
    pub object_sha256: String,
    pub cipher: &'static str,
    pub codec: &'static str,
    pub nonce_b64u: String,
    pub aad_b64u: String,
    pub dek_b64u: SecretValue,
}

/// Serialized only into a verified actor's no-store HTTP response.
#[derive(Debug, Serialize)]
pub struct DeliveryGrant {
    pub schema: &'static str,
    pub chapter_id: String,
    pub version_id: String,
    pub expires_at: String,
    pub content: GrantedContent,
    pub protected_mode: &'static str,
    pub assets: Vec<GrantedContent>,
}

impl DeliveryGrant {
    pub fn for_pinned_version(
        pinned: ChapterVersionRef,
        expires_at: String,
        content: GrantedContent,
        assets: Vec<GrantedContent>,
    ) -> Self {
        Self {
            schema: PAID_DELIVERY_SCHEMA,
            chapter_id: pinned.chapter_id.wire(),
            version_id: pinned.version_id.wire(),
            expires_at,
            content,
            protected_mode: "pua_v1",
            assets,
        }
    }
}

/// Private encrypted image response; its media type is deliberately not
/// supplied by a browser or inferred from an arbitrary S3 path. H verifies
/// decrypted image magic before creating a Blob and keeps the bytes in memory.
#[derive(Debug, Serialize)]
pub struct AssetDeliveryGrant {
    pub schema: &'static str,
    pub chapter_id: String,
    pub version_id: String,
    pub object_id: String,
    pub expires_at: String,
    pub content: GrantedContent,
}

impl AssetDeliveryGrant {
    pub fn for_pinned_asset(
        pinned: ChapterVersionRef,
        object_id: &ObjectId,
        expires_at: String,
        content: GrantedContent,
    ) -> Self {
        Self {
            schema: "tor.paid_asset_delivery.v1",
            chapter_id: pinned.chapter_id.wire(),
            version_id: pinned.version_id.wire(),
            object_id: object_id.as_str().to_owned(),
            expires_at,
            content,
        }
    }
}

/// D is the sole source of entitlement. No version_id from the client.
#[async_trait]
pub trait EntitlementPort: Send + Sync {
    async fn resolve_entitlement(
        &self,
        actor: Actor,
        chapter_id: PositiveId,
        purchase_id: Option<PositiveId>,
    ) -> Result<EntitlementDecision, DeliveryError>;
}

/// B resolves the immutable object belonging to the trusted pinned version.
#[async_trait]
pub trait ChapterVersionPort: Send + Sync {
    async fn encrypted_chapter(
        &self,
        pinned: ChapterVersionRef,
    ) -> Result<Option<EncryptedObjectRef>, DeliveryError>;
}

/// B alone resolves a private image of the exact D-authorized edition.
/// No actor, purchase ID, public URL or browser-selected version reaches B.
#[async_trait]
pub trait ChapterAssetPort: Send + Sync {
    async fn encrypted_asset(
        &self,
        pinned: ChapterVersionRef,
        object_id: &ObjectId,
    ) -> Result<Option<EncryptedObjectRef>, DeliveryError>;
}

/// Exact B membership for an already C-authorized encrypted FREE edition.
/// This is not a reader entitlement. Unlike the old paid image lookup, the
/// current tariff is not part of this physical identity.
#[async_trait]
pub trait FreeEditionAssetPort: Send + Sync {
    async fn encrypted_free_edition_asset(
        &self,
        pinned: ChapterVersionRef,
        body: &ObjectId,
        asset: &ObjectId,
    ) -> Result<Option<EncryptedObjectRef>, DeliveryError>;
}

/// G checks attached private object state before signing; never accepts an
/// arbitrary browser-provided object key, host, bucket or version.
#[async_trait]
pub trait PrivateObjectDeliveryPort: Send + Sync {
    async fn grant_verified_object(
        &self,
        object: &EncryptedObjectRef,
        ttl: Duration,
    ) -> Result<GrantedContent, DeliveryError>;

    /// Separate internal grant for a C-authorized exact current or saved
    /// FREE edition. The body and asset must share a verified release.
    /// C repeats its live entitlement after this operation returns.
    async fn grant_verified_free_edition_asset(
        &self,
        _pinned: ChapterVersionRef,
        _body: &ObjectId,
        _object: &EncryptedObjectRef,
        _ttl: Duration,
    ) -> Result<GrantedContent, DeliveryError> {
        Err(DeliveryError::Denied)
    }

    /// An exceptional G operation for an already A-session-authorized site
    /// administrator inspecting a B-attached private image during a hold.
    /// C must revalidate the same live administrator entitlement AFTER signing.
    /// Never call this for a direct purchase or a Layer subscriber.
    async fn grant_verified_admin_asset(
        &self,
        _object: &EncryptedObjectRef,
        _ttl: Duration,
    ) -> Result<GrantedContent, DeliveryError> {
        Err(DeliveryError::Denied)
    }
}

/// Physical placement hint for an already C/D-authorized exact edition.
/// This is not an entitlement and must never be accepted from the browser.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SelectedCipherPlacement {
    Single { generation: i64 },
    Pack { generation: i64 },
}

/// One G adapter supplies both the placement hint and the guarded signer.
/// A direct grant must independently reject PACK and recheck SINGLE generation.
#[async_trait]
pub trait SelectedSingleDeliveryPort: PrivateObjectDeliveryPort {
    async fn placement(
        &self,
        object: &EncryptedObjectRef,
    ) -> Result<SelectedCipherPlacement, DeliveryError>;
}

/// Server-only G source port. C resolves and revalidates the live exact
/// reading authority before and after the call. No user-provided object key,
/// URL or wrapping material, no browser capability, no persistent plaintext.
#[async_trait]
pub trait VerifiedChapterSourcePort: Send + Sync {
    async fn read_verified_chapter(
        &self,
        pinned: ChapterVersionRef,
        encrypted: &EncryptedObjectRef,
        plaintext_sha256: &[u8; 32],
    ) -> Result<String, DeliveryError>;
}

/** Server-only verified image, never an S3 URL or a browser decryption key. */
pub struct VerifiedAssetSource {
    pub media_type: &'static str,
    pub bytes: Vec<u8>,
}

/// G verifies exact body/asset membership and reads authenticated image bytes.
/// C must authorize and recheck the complete reading identity around this I/O.
#[async_trait]
pub trait VerifiedAssetSourcePort: Send + Sync {
    async fn read_verified_free_edition_asset(
        &self,
        pinned: ChapterVersionRef,
        body: &ObjectId,
        encrypted: &EncryptedObjectRef,
    ) -> Result<VerifiedAssetSource, DeliveryError>;
}

#[cfg(test)]
mod const_tests {
    use super::*;

    #[test]
    fn positive_id_and_codec_const_contracts() {
        const FIRST: PositiveId = match PositiveId::new(1) {
            Ok(id) => id,
            Err(_) => panic!("positive id"),
        };
        const LAST: PositiveId = match PositiveId::new(i64::MAX) {
            Ok(id) => id,
            Err(_) => panic!("positive id"),
        };
        const VALUES: [i64; 2] = [FIRST.get(), LAST.get()];
        const INVALID: [Result<PositiveId, ContractError>; 3] = [
            PositiveId::new(0),
            PositiveId::new(-1),
            PositiveId::new(i64::MIN),
        ];
        const CODECS: [&str; 2] = [ContentCodec::Gzip.wire(), ContentCodec::None.wire()];
        assert_eq!(VALUES, [1, i64::MAX]);
        assert_eq!(INVALID, [Err(ContractError::InvalidId); 3]);
        assert_eq!(CODECS, ["gzip", "none"]);
    }
}
