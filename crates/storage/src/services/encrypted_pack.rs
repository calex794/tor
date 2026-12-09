//! DROP-U1m: inert physical packing of existing encrypted chapter envelopes.
//! No new crypto format, tariff, SQL placement, reader grant or live worker.
//! Input members are trusted B/G inventory, never browser-selected metadata.
use crate::{
    domain::provider::{valid_ciphertext_size, valid_private_bucket, StorageError},
    services::{
        crypto::sha256_bytes, free_pack_proof::MAX_PROOF_MEMBERS,
        free_placement::MAX_FREE_PACK_BYTES,
    },
};
use std::collections::HashSet;
use tor_contracts::paid_delivery::{ChapterVersionRef, EncryptedObjectKind, ObjectId, ObjectRef};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EncryptedPackMember {
    pub pinned: ChapterVersionRef,
    pub object: ObjectRef,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EncryptedPackTarget {
    id: ObjectId,
    bucket: String,
    key: String,
    size: u64,
    sha256: [u8; 32],
}

impl EncryptedPackTarget {
    pub fn id(&self) -> &ObjectId {
        &self.id
    }

    pub fn bucket(&self) -> &str {
        &self.bucket
    }

    pub fn key(&self) -> &str {
        &self.key
    }

    pub fn size(&self) -> u64 {
        self.size
    }

    pub fn sha256(&self) -> &[u8; 32] {
        &self.sha256
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EncryptedPackFrame {
    target: EncryptedPackTarget,
    member: EncryptedPackMember,
    offset: u64,
}

impl EncryptedPackFrame {
    /// Reconstruct only after an exact committed catalog join, never from
    /// HTTP input. This checks geometry; the selected range still needs SHA.
    #[cfg(feature = "pg")]
    pub(crate) fn from_catalog(
        id: ObjectId,
        bucket: String,
        size: u64,
        sha256: [u8; 32],
        member: EncryptedPackMember,
        offset: u64,
    ) -> Result<Self, StorageError> {
        if !valid_private_bucket(&bucket)
            || !(17..=MAX_FREE_PACK_BYTES).contains(&size)
            || sha256 == [0; 32]
            || member.object.kind != EncryptedObjectKind::Chapter
            || !valid_ciphertext_size(&member.object)
            || member.object.sha256_ciphertext == [0; 32]
            || offset
                .checked_add(member.object.size_bytes)
                .is_none_or(|end| end > size)
        {
            return Err(StorageError::Invalid);
        }
        let target = EncryptedPackTarget {
            key: format!("private/encrypted-packs/{}.bin", id.as_str()),
            id,
            bucket,
            size,
            sha256,
        };
        Ok(Self {
            target,
            member,
            offset,
        })
    }

    pub fn target(&self) -> &EncryptedPackTarget {
        &self.target
    }

    pub fn member(&self) -> &EncryptedPackMember {
        &self.member
    }

    pub fn size(&self) -> u64 {
        self.member.object.size_bytes
    }

    #[cfg(feature = "pg")]
    pub(crate) fn offset(&self) -> u64 {
        self.offset
    }

    fn last_byte(&self) -> u64 {
        self.offset + self.size() - 1
    }

    pub fn gateway_range(&self) -> String {
        format!("bytes={}-{}", self.offset, self.last_byte())
    }

    pub fn content_range(&self) -> String {
        format!(
            "bytes {}-{}/{}",
            self.offset,
            self.last_byte(),
            self.target.size
        )
    }

    /// This proves only exact ciphertext, not authorization or valid plaintext.
    /// The existing registered AES-GCM opener still checks AAD, KEK and digest.
    pub fn verify_ciphertext(&self, bytes: &[u8]) -> Result<(), StorageError> {
        if bytes.len() as u64 != self.size()
            || sha256_bytes(bytes) != self.member.object.sha256_ciphertext
        {
            return Err(StorageError::Corrupt);
        }
        Ok(())
    }
}

/// Trusted server-only range transport, independent of signed object delivery.
#[async_trait::async_trait]
pub trait EncryptedPackFrameStore: Send + Sync {
    async fn fetch_encrypted_frame(
        &self,
        frame: &EncryptedPackFrame,
    ) -> Result<Vec<u8>, StorageError>;
}

pub struct PreparedEncryptedPack {
    target: EncryptedPackTarget,
    members: Vec<EncryptedPackMember>,
    bytes: Vec<u8>,
}

/// A receipt exists only after whole-object readback of the exact proposal.
/// Persistence/activation must later bind this to the approved B inventory.
#[derive(Debug)]
pub struct VerifiedEncryptedPack {
    target: EncryptedPackTarget,
    frames: Vec<EncryptedPackFrame>,
}

impl VerifiedEncryptedPack {
    pub fn target(&self) -> &EncryptedPackTarget {
        &self.target
    }

    #[cfg(feature = "pg")]
    pub(crate) fn frames(&self) -> &[EncryptedPackFrame] {
        &self.frames
    }

    pub fn frame(
        &self,
        authoritative: &EncryptedPackMember,
    ) -> Result<&EncryptedPackFrame, StorageError> {
        self.frames
            .iter()
            .find(|frame| &frame.member == authoritative)
            .ok_or(StorageError::Conflict)
    }
}

fn approved_size(members: &[EncryptedPackMember]) -> Result<u64, StorageError> {
    if members.is_empty() || members.len() > MAX_PROOF_MEMBERS {
        return Err(StorageError::Invalid);
    }
    let mut versions = HashSet::new();
    let mut objects = HashSet::new();
    let mut total = 0_u64;
    for member in members {
        if member.object.kind != EncryptedObjectKind::Chapter
            || !valid_ciphertext_size(&member.object)
            || member.object.sha256_ciphertext == [0; 32]
            || !versions.insert(member.pinned.version_id.get())
            || !objects.insert(member.object.object_id.as_str())
        {
            return Err(StorageError::Invalid);
        }
        total = total
            .checked_add(member.object.size_bytes)
            .filter(|sum| *sum <= MAX_FREE_PACK_BYTES)
            .ok_or(StorageError::Invalid)?;
    }
    Ok(total)
}

/// Concatenate already independently encrypted, gzip-compressed chapter
/// bytes. Do not inflate, re-compress, decrypt, re-encrypt or change IDs.
/// The ordered in-memory descriptor is a prototype, not a persisted format.
pub fn prepare_encrypted_pack(
    bucket: &str,
    pack_id: &ObjectId,
    sources: &[(EncryptedPackMember, Vec<u8>)],
) -> Result<PreparedEncryptedPack, StorageError> {
    if !valid_private_bucket(bucket) || sources.len() > MAX_PROOF_MEMBERS {
        return Err(StorageError::Invalid);
    }
    let members: Vec<_> = sources.iter().map(|(member, _)| member.clone()).collect();
    let size = approved_size(&members)?;
    for (member, bytes) in sources {
        if bytes.len() as u64 != member.object.size_bytes
            || sha256_bytes(bytes) != member.object.sha256_ciphertext
        {
            return Err(StorageError::Corrupt);
        }
    }
    let capacity = usize::try_from(size).map_err(|_| StorageError::Invalid)?;
    let mut bytes = Vec::with_capacity(capacity);
    for (_, ciphertext) in sources {
        bytes.extend_from_slice(ciphertext);
    }
    let target = EncryptedPackTarget {
        id: pack_id.clone(),
        bucket: bucket.to_owned(),
        key: format!("private/encrypted-packs/{}.bin", pack_id.as_str()),
        size,
        sha256: sha256_bytes(&bytes),
    };
    Ok(PreparedEncryptedPack {
        target,
        members,
        bytes,
    })
}

impl PreparedEncryptedPack {
    pub fn target(&self) -> &EncryptedPackTarget {
        &self.target
    }

    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// G's offline proof: actual independently downloaded bytes must agree
    /// with the complete original inventory and the entire immutable object.
    pub fn verify_download(
        &self,
        downloaded: &[u8],
    ) -> Result<VerifiedEncryptedPack, StorageError> {
        if approved_size(&self.members)? != self.target.size
            || downloaded.len() as u64 != self.target.size
            || sha256_bytes(downloaded) != self.target.sha256
        {
            return Err(StorageError::Corrupt);
        }
        let mut frames = Vec::with_capacity(self.members.len());
        let mut offset = 0_u64;
        for member in &self.members {
            let frame = EncryptedPackFrame {
                target: self.target.clone(),
                member: member.clone(),
                offset,
            };
            let end = offset
                .checked_add(frame.size())
                .ok_or(StorageError::Corrupt)?;
            let start_index = usize::try_from(offset).map_err(|_| StorageError::Corrupt)?;
            let end_index = usize::try_from(end).map_err(|_| StorageError::Corrupt)?;
            let ciphertext = downloaded
                .get(start_index..end_index)
                .ok_or(StorageError::Corrupt)?;
            frame.verify_ciphertext(ciphertext)?;
            frames.push(frame);
            offset = end;
        }
        Ok(VerifiedEncryptedPack {
            target: self.target.clone(),
            frames,
        })
    }
}

#[cfg(test)]
mod tests;
