//! Private S3 storage for immutable ciphertext only. No plaintext, browser key
//! inputs, public buckets, automatic creation of buckets or anonymous fallback.
use async_trait::async_trait;
use aws_sdk_s3::{presigning::PresigningConfig, primitives::ByteStream, Client};
use std::{sync::Arc, time::Duration};
use tokio::io::AsyncReadExt;
use tor_contracts::paid_delivery::{validate_signed_get_ttl, ObjectRef, SecretValue};

use super::chapter_s3_metrics::{self as metrics, Operation, Scope};
use super::presign_metadata::{MetadataKey, PresignMetadataCache, PresignMetadataStats};

use crate::{
    domain::{
        gc::GcClaim,
        object_keys::{PrivateObjectKey, ENCRYPTED_CONTENT_TYPE},
        provider::{valid_ciphertext_size, valid_private_bucket, StorageError},
    },
    services::{
        bounded_body::read_bounded_body, crypto::sha256_bytes, gc::OrphanDeletePort,
        provider::PrivateObjectStore,
    },
};

#[derive(Clone)]
pub struct S3PrivateStore {
    client: Client,
    bucket: String,
    presign_metadata: Option<Arc<PresignMetadataCache>>,
}

impl S3PrivateStore {
    /// This fixed private bucket comes from trusted G configuration, never
    /// a user-supplied chapter request. Only legal DNS-compatible names.
    pub fn new(client: Client, private_bucket: String) -> Result<Self, StorageError> {
        if !valid_private_bucket(&private_bucket) {
            return Err(StorageError::Invalid);
        }
        Ok(Self {
            client,
            bucket: private_bucket,
            presign_metadata: None,
        })
    }

    /// Explicit reader-only opt-in. The original store, fresh HEAD/GET,
    /// writes and reconciliation retain their uncached behavior.
    pub fn with_cached_presign(mut self) -> Self {
        self.presign_metadata = Some(Arc::new(PresignMetadataCache::new(Scope::EncryptedSingle)));
        self
    }

    pub fn presign_metadata_stats(&self) -> Option<PresignMetadataStats> {
        self.presign_metadata.as_ref().map(|cache| cache.stats())
    }

    fn key(object: &ObjectRef) -> String {
        PrivateObjectKey::for_object(object.kind, &object.object_id)
            .as_str()
            .to_owned()
    }

    fn valid(object: &ObjectRef) -> bool {
        valid_ciphertext_size(object) && object.sha256_ciphertext != [0_u8; 32]
    }

    fn head_is_exact(
        object: &ObjectRef,
        size: Option<i64>,
        content_type: Option<&str>,
        content_encoding: Option<&str>,
        expected: Option<&str>,
    ) -> bool {
        size.is_some_and(|length| u64::try_from(length) == Ok(object.size_bytes))
            && content_type == Some(ENCRYPTED_CONTENT_TYPE)
            && content_encoding.is_none()
            && expected == Some(hex::encode(object.sha256_ciphertext).as_str())
    }
}

#[async_trait]
impl PrivateObjectStore for S3PrivateStore {
    async fn put_immutable(
        &self,
        object: &ObjectRef,
        ciphertext: &[u8],
    ) -> Result<(), StorageError> {
        if !Self::valid(object)
            || ciphertext.len() as u64 != object.size_bytes
            || sha256_bytes(ciphertext) != object.sha256_ciphertext
        {
            return Err(StorageError::Invalid);
        }
        // The provider MUST honor If-None-Match: *. Never do check-then-put:
        // two writers could otherwise overwrite the same immutable edition.
        metrics::request(Scope::EncryptedSingle, Operation::Put);
        let written = self
            .client
            .put_object()
            .bucket(&self.bucket)
            .key(Self::key(object))
            .content_type(ENCRYPTED_CONTENT_TYPE)
            .metadata("sha256", hex::encode(object.sha256_ciphertext))
            .if_none_match("*")
            .body(ByteStream::from(ciphertext.to_vec()))
            .send()
            .await;
        match written {
            Ok(_) => {}
            Err(error) => {
                use aws_sdk_s3::error::ProvideErrorMetadata;
                let conflict = error
                    .as_service_error()
                    .and_then(|value| value.code())
                    .is_some_and(|code| {
                        matches!(code, "PreconditionFailed" | "ConditionalRequestConflict")
                    });
                return Err(if conflict {
                    StorageError::Conflict
                } else {
                    StorageError::Unavailable
                });
            }
        }
        if !self.head_verified(object).await? {
            return Err(StorageError::Corrupt);
        }
        Ok(())
    }

    async fn head_verified(&self, object: &ObjectRef) -> Result<bool, StorageError> {
        if !Self::valid(object) {
            return Err(StorageError::Invalid);
        }
        metrics::request(Scope::EncryptedSingle, Operation::Head);
        let response = self
            .client
            .head_object()
            .bucket(&self.bucket)
            .key(Self::key(object))
            .send()
            .await
            .map_err(|_| StorageError::Unavailable)?;
        Ok(Self::head_is_exact(
            object,
            response.content_length(),
            response.content_type(),
            response.content_encoding(),
            response
                .metadata()
                .and_then(|values| values.get("sha256"))
                .map(String::as_str),
        ))
    }

    async fn get_verified(&self, object: &ObjectRef) -> Result<Vec<u8>, StorageError> {
        if !Self::valid(object) {
            return Err(StorageError::Invalid);
        }
        metrics::request(Scope::EncryptedSingle, Operation::Get);
        let response = self
            .client
            .get_object()
            .bucket(&self.bucket)
            .key(Self::key(object))
            .send()
            .await
            .map_err(|_| StorageError::Unavailable)?;
        if !Self::head_is_exact(
            object,
            response.content_length(),
            response.content_type(),
            response.content_encoding(),
            response
                .metadata()
                .and_then(|values| values.get("sha256"))
                .map(String::as_str),
        ) {
            return Err(StorageError::Corrupt);
        }
        // HEAD and Content-Length can both lie: bound the response stream too.
        let bytes = read_bounded_body(response.body.into_async_read(), object.size_bytes).await?;
        if bytes.len() as u64 != object.size_bytes
            || sha256_bytes(&bytes) != object.sha256_ciphertext
        {
            return Err(StorageError::Corrupt);
        }
        metrics::verified_bytes(Scope::EncryptedSingle, bytes.len() as u64);
        Ok(bytes)
    }

    async fn presign_verified(
        &self,
        object: &ObjectRef,
        ttl: Duration,
    ) -> Result<SecretValue, StorageError> {
        if !Self::valid(object) || validate_signed_get_ttl(ttl).is_err() {
            return Err(StorageError::Invalid);
        }
        if let Some(cache) = &self.presign_metadata
            && object.kind == tor_contracts::paid_delivery::EncryptedObjectKind::Chapter
        {
            cache
                .verify(
                    MetadataKey {
                        key: Self::key(object),
                        size: object.size_bytes,
                        digest: object.sha256_ciphertext,
                    },
                    || self.head_verified(object),
                )
                .await?;
        } else if !self.head_verified(object).await? {
            return Err(StorageError::Corrupt);
        }
        let config = PresigningConfig::expires_in(ttl).map_err(|_| StorageError::Invalid)?;
        let signed = self
            .client
            .get_object()
            .bucket(&self.bucket)
            .key(Self::key(object))
            .presigned(config)
            .await
            .map_err(|_| StorageError::Unavailable)?;
        let url = signed.uri().to_string();
        if !url.starts_with("https://")
            && !url.starts_with("http://127.0.0.1:")
            && !url.starts_with("http://localhost:")
        {
            return Err(StorageError::Unavailable);
        }
        SecretValue::new(url).map_err(|_| StorageError::Unavailable)
    }
}

/// Separate G-only capability. No web handler or user-supplied key can
/// invoke this method; the argument is a GcClaim minted by a fenced PG lease.
#[async_trait]
impl OrphanDeletePort for S3PrivateStore {
    async fn delete_claimed(&self, claim: &GcClaim) -> Result<(), StorageError> {
        if claim.bucket() != self.bucket {
            return Err(StorageError::Invalid);
        }
        // The claim constructor already proved canonical key + private bucket.
        metrics::request(Scope::EncryptedSingle, Operation::Delete);
        self.client
            .delete_object()
            .bucket(&self.bucket)
            .key(claim.key().as_str())
            .send()
            .await
            .map_err(|_| StorageError::Unavailable)?;

        // Do not finalize the registry merely because DELETE was accepted.
        // In an eventually consistent or failing provider, a HEAD may still
        // reveal bytes or an outage. Only an explicit missing-object response
        // is evidence for completing the fenced PG lease.
        metrics::request(Scope::EncryptedSingle, Operation::Head);
        let head = self
            .client
            .head_object()
            .bucket(&self.bucket)
            .key(claim.key().as_str())
            .send()
            .await;
        match head {
            Ok(_) => Err(StorageError::Conflict),
            Err(error) => {
                use aws_sdk_s3::error::ProvideErrorMetadata;
                let missing = error
                    .as_service_error()
                    .and_then(|value| value.code())
                    .is_some_and(|code| matches!(code, "NotFound" | "NoSuchKey" | "404"));
                if missing {
                    Ok(())
                } else {
                    Err(StorageError::Unavailable)
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;

/// Read-only listing: no DELETE, GET, public URL or untrusted prefix.
#[async_trait]
impl crate::services::reconciliation::PrivateInventoryLister for S3PrivateStore {
    fn private_bucket(&self) -> &str {
        &self.bucket
    }

    async fn list_private_page(
        &self,
        scope: crate::services::reconciliation::PrivateScope,
        continuation: Option<&str>,
    ) -> Result<crate::services::reconciliation::PrivateInventoryPage, StorageError> {
        use crate::services::reconciliation::{ListedPrivateObject, PrivateInventoryPage};

        metrics::request(Scope::EncryptedSingle, Operation::List);
        let page = self
            .client
            .list_objects_v2()
            .bucket(&self.bucket)
            .prefix(scope.prefix())
            .max_keys(1000)
            .set_continuation_token(continuation.map(str::to_owned))
            .send()
            .await
            .map_err(|_| StorageError::Unavailable)?;

        let objects = page
            .contents()
            .iter()
            .map(|entry| ListedPrivateObject {
                key: entry.key().unwrap_or("").to_owned(),
                size_bytes: entry.size(),
                modified_at: entry
                    .last_modified()
                    .and_then(|date| u64::try_from(date.secs()).ok())
                    .and_then(|secs| std::time::UNIX_EPOCH.checked_add(Duration::from_secs(secs))),
            })
            .collect();
        Ok(PrivateInventoryPage {
            objects,
            continuation: page.next_continuation_token().map(str::to_owned),
        })
    }
}

/// G-09 reverse reconciliation. Only a known private bucket and an immutable
/// canonical ObjectRef from PostgreSQL may be checked; no body is downloaded.
#[async_trait]
impl crate::services::reconciliation::PrivateRegisteredHead for S3PrivateStore {
    fn private_bucket(&self) -> &str {
        &self.bucket
    }

    async fn head_registered(
        &self,
        object: &ObjectRef,
    ) -> Result<crate::services::reconciliation::RegisteredHeadResult, StorageError> {
        use crate::services::reconciliation::RegisteredHeadResult;
        if !Self::valid(object) {
            return Err(StorageError::Invalid);
        }
        metrics::request(Scope::EncryptedSingle, Operation::Head);
        let head = self
            .client
            .head_object()
            .bucket(&self.bucket)
            .key(Self::key(object))
            .send()
            .await;
        match head {
            Ok(response) => Ok(
                if Self::head_is_exact(
                    object,
                    response.content_length(),
                    response.content_type(),
                    response.content_encoding(),
                    response
                        .metadata()
                        .and_then(|values| values.get("sha256"))
                        .map(String::as_str),
                ) {
                    RegisteredHeadResult::Present
                } else {
                    RegisteredHeadResult::MetadataMismatch
                },
            ),
            Err(error) => {
                use aws_sdk_s3::error::ProvideErrorMetadata;
                let missing = error
                    .as_service_error()
                    .and_then(|value| value.code())
                    .is_some_and(|code| matches!(code, "NotFound" | "NoSuchKey" | "404"));
                if missing {
                    Ok(RegisteredHeadResult::Missing)
                } else {
                    // 403/5xx, expired credentials, network failures and any
                    // unrecognised response are NOT proof that an object is absent.
                    Err(StorageError::Unavailable)
                }
            }
        }
    }
}

/// Opt-in G-09 ciphertext audit. Unlike HEAD this independently hashes
/// actual GET bytes; the server never sends those bytes to any HTTP client.
#[async_trait]
impl crate::services::reconciliation::PrivateRegisteredBodyProbe for S3PrivateStore {
    fn private_bucket(&self) -> &str {
        &self.bucket
    }

    async fn probe_registered_body(
        &self,
        object: &ObjectRef,
    ) -> Result<crate::services::reconciliation::RegisteredBodyResult, StorageError> {
        use crate::services::reconciliation::{RegisteredBodyResult, G09_BODY_GET_MAX_BYTES};
        // Per-object cap is stricter than the publication limit (16 MiB).
        // Out-of-scope objects are unknown, never counted as corrupted.
        if !Self::valid(object) || object.size_bytes > G09_BODY_GET_MAX_BYTES {
            return Err(StorageError::Invalid);
        }
        metrics::request(Scope::EncryptedSingle, Operation::Get);
        let response = self
            .client
            .get_object()
            .bucket(&self.bucket)
            .key(Self::key(object))
            .send()
            .await;
        let response = match response {
            Ok(response) => response,
            Err(error) => {
                use aws_sdk_s3::error::ProvideErrorMetadata;
                let missing = error
                    .as_service_error()
                    .and_then(|value| value.code())
                    .is_some_and(|code| matches!(code, "NotFound" | "NoSuchKey" | "404"));
                return if missing {
                    Ok(RegisteredBodyResult::Missing)
                } else {
                    Err(StorageError::Unavailable)
                };
            }
        };
        let metadata_matches = Self::head_is_exact(
            object,
            response.content_length(),
            response.content_type(),
            response.content_encoding(),
            response
                .metadata()
                .and_then(|m| m.get("sha256"))
                .map(String::as_str),
        );
        // Never trust Content-Length to protect the memory bound.
        let mut reader = response
            .body
            .into_async_read()
            .take(G09_BODY_GET_MAX_BYTES + 1);
        let capacity =
            usize::try_from(object.size_bytes.min(65_536)).map_err(|_| StorageError::Invalid)?;
        let mut bytes = Vec::with_capacity(capacity);
        reader
            .read_to_end(&mut bytes)
            .await
            .map_err(|_| StorageError::Unavailable)?;
        if bytes.len() as u64 != object.size_bytes
            || sha256_bytes(&bytes) != object.sha256_ciphertext
        {
            return Ok(RegisteredBodyResult::BodyMismatch);
        }
        Ok(if metadata_matches {
            RegisteredBodyResult::Verified
        } else {
            RegisteredBodyResult::MetadataMismatch
        })
    }
}
