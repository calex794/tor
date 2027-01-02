//! DROP-U1m: offline immutable ciphertext PACK proof and exact Range read.
//! No signing operation, browser API, active placement or worker wiring.
use super::chapter_s3_metrics::{self as metrics, Operation, Scope};
use crate::{
    domain::provider::StorageError,
    services::{
        bounded_body::read_bounded_body,
        encrypted_pack::{
            EncryptedPackFrame, EncryptedPackFrameStore, PreparedEncryptedPack,
            VerifiedEncryptedPack,
        },
        free_pack_read::PackReadDeadline,
    },
};
use aws_sdk_s3::{primitives::ByteStream, Client};
use std::time::Duration;
use tokio::sync::Semaphore;

static PROOF_SLOT: Semaphore = Semaphore::const_new(1);

#[derive(Clone)]
pub struct S3EncryptedPackStore {
    client: Client,
}

impl S3EncryptedPackStore {
    pub fn new(client: Client) -> Self {
        Self { client }
    }

    /// Only a reviewed offline B/G job may invoke this. Lost PUT ACK or
    /// existing key is ambiguous; verify by an independent complete GET.
    pub async fn upload_and_verify(
        &self,
        prepared: &PreparedEncryptedPack,
    ) -> Result<VerifiedEncryptedPack, StorageError> {
        let _slot = PROOF_SLOT
            .try_acquire()
            .map_err(|_| StorageError::Unavailable)?;
        // Keep the proof slot alive until the completed/cancelled future is dropped.
        let proof = tokio::time::timeout(Duration::from_secs(30), async {
            let target = prepared.target();
            metrics::request(Scope::EncryptedPack, Operation::Put);
            let _ = self
                .client
                .put_object()
                .bucket(target.bucket())
                .key(target.key())
                .content_type("application/octet-stream")
                .cache_control("private, no-store")
                .metadata("sha256", hex::encode(target.sha256()))
                .if_none_match("*")
                .body(ByteStream::from(prepared.bytes().to_vec()))
                .send()
                .await;
            metrics::request(Scope::EncryptedPack, Operation::Get);
            let response = self
                .client
                .get_object()
                .bucket(target.bucket())
                .key(target.key())
                .send()
                .await
                .map_err(|_| StorageError::Unavailable)?;
            if !response
                .content_length()
                .is_some_and(|length| u64::try_from(length) == Ok(target.size()))
                || response.content_range().is_some()
                || response.content_encoding().is_some()
            {
                return Err(StorageError::Corrupt);
            }
            let bytes = read_bounded_body(response.body.into_async_read(), target.size()).await?;
            prepared.verify_download(&bytes)
        })
        .await
        .map_err(|_| StorageError::Unavailable)??;
        Ok(proof)
    }

    /// Trusted G callers only; C/D must separately authorize the exact
    /// edition and recheck after verified decryption. Returns ciphertext,
    /// never a bearer URL, key, whole PACK or reader entitlement.
    pub async fn fetch_frame(&self, frame: &EncryptedPackFrame) -> Result<Vec<u8>, StorageError> {
        let deadline = PackReadDeadline::start();
        metrics::request(Scope::EncryptedPack, Operation::RangeGet);
        let response = deadline
            .wait(
                self.client
                    .get_object()
                    .bucket(frame.target().bucket())
                    .key(frame.target().key())
                    .range(frame.gateway_range())
                    .send(),
            )
            .await?
            .map_err(|_| StorageError::Unavailable)?;
        if !response_metadata_matches(
            frame,
            response.content_range(),
            response.content_length(),
            response.content_encoding(),
        ) || response
            .metadata()
            .and_then(|meta| meta.get("sha256"))
            .is_some_and(|digest| digest != &hex::encode(frame.target().sha256()))
        {
            return Err(StorageError::Corrupt);
        }
        let bytes = deadline
            .wait(read_bounded_body(
                response.body.into_async_read(),
                frame.size(),
            ))
            .await??;
        frame.verify_ciphertext(&bytes)?;
        metrics::verified_bytes(Scope::EncryptedPack, bytes.len() as u64);
        Ok(bytes)
    }
}

#[async_trait::async_trait]
impl EncryptedPackFrameStore for S3EncryptedPackStore {
    async fn fetch_encrypted_frame(
        &self,
        frame: &EncryptedPackFrame,
    ) -> Result<Vec<u8>, StorageError> {
        self.fetch_frame(frame).await
    }
}

pub fn response_metadata_matches(
    frame: &EncryptedPackFrame,
    content_range: Option<&str>,
    content_length: Option<i64>,
    content_encoding: Option<&str>,
) -> bool {
    content_range == Some(frame.content_range().as_str())
        && content_length.is_some_and(|length| u64::try_from(length) == Ok(frame.size()))
        && content_encoding.is_none()
}
