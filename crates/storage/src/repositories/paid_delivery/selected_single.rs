//! DIRECT-02: opt-in signer for an actively selected encrypted SINGLE.
//! This is a physical placement guard, not an entitlement or HTTP route.
use super::PgPrivateDelivery;
use crate::{
    domain::provider::StorageError,
    repositories::encrypted_pack_catalog::PgEncryptedPackCatalog,
    services::{
        crypto::chapter_aad, encrypted_pack::EncryptedPackMember, provider::PrivateObjectStore,
    },
};
use async_trait::async_trait;
use std::{sync::Arc, time::Duration};
pub use tor_contracts::paid_delivery::SelectedCipherPlacement;
use tor_contracts::paid_delivery::{
    ChapterVersionRef, ContentCodec, DeliveryError, EncryptedObjectKind, EncryptedObjectRef,
    GrantedContent, ObjectId, PositiveId, PrivateObjectDeliveryPort, SelectedSingleDeliveryPort,
};

/// Preserve the legacy signer for its existing callers. Hybrid readers will
/// explicitly select this adapter for direct delivery of bodyless editions.
pub struct PgSelectedSingleDelivery<S> {
    delivery: Arc<PgPrivateDelivery<S>>,
}

impl<S: PrivateObjectStore> PgSelectedSingleDelivery<S> {
    pub fn new(delivery: Arc<PgPrivateDelivery<S>>) -> Self {
        Self { delivery }
    }

    /// Resolve the exact released, attached edition using the existing G
    /// catalog. A missing or corrupt selection never means SINGLE.
    pub async fn placement(
        &self,
        object: &EncryptedObjectRef,
    ) -> Result<SelectedCipherPlacement, DeliveryError> {
        if object.object.kind != EncryptedObjectKind::Chapter || object.codec != ContentCodec::Gzip
        {
            return Err(DeliveryError::Invalid);
        }
        let pinned = chapter_identity(&object.aad, &object.object.object_id)?;
        let member = EncryptedPackMember {
            pinned,
            object: object.object.clone(),
        };
        let selection = PgEncryptedPackCatalog::new(self.delivery.pool.clone())
            .selection(&member, &self.delivery.private_bucket)
            .await
            .map_err(|error| match error {
                StorageError::Conflict => DeliveryError::Conflict,
                _ => DeliveryError::Unavailable,
            })?;
        Ok(if selection.pack.is_some() {
            SelectedCipherPlacement::Pack {
                generation: selection.generation,
            }
        } else {
            SelectedCipherPlacement::Single {
                generation: selection.generation,
            }
        })
    }
}

/// AAD is provided by B, not the browser. Reconstruct the existing canonical
/// AAD to reject malformed identity before any placement query or S3 signing.
fn chapter_identity(aad: &[u8], object: &ObjectId) -> Result<ChapterVersionRef, DeliveryError> {
    let text = std::str::from_utf8(aad).map_err(|_| DeliveryError::Invalid)?;
    let mut fields = text.split('\n');
    if fields.next() != Some("tor.encrypted.chapter.v1") {
        return Err(DeliveryError::Invalid);
    }
    let id = |field: Option<&str>| {
        field
            .and_then(|value| value.parse::<i64>().ok())
            .and_then(|value| PositiveId::new(value).ok())
            .ok_or(DeliveryError::Invalid)
    };
    let pinned = ChapterVersionRef {
        chapter_id: id(fields.next())?,
        version_id: id(fields.next())?,
    };
    if fields.next() != Some(object.as_str()) {
        return Err(DeliveryError::Invalid);
    }
    let digest: [u8; 32] = hex::decode(fields.next().ok_or(DeliveryError::Invalid)?)
        .map_err(|_| DeliveryError::Invalid)?
        .try_into()
        .map_err(|_| DeliveryError::Invalid)?;
    if digest == [0; 32] || chapter_aad(pinned, object, &digest) != aad {
        return Err(DeliveryError::Invalid);
    }
    Ok(pinned)
}

fn require_same_single(
    before: SelectedCipherPlacement,
    after: SelectedCipherPlacement,
) -> Result<(), DeliveryError> {
    if matches!(before, SelectedCipherPlacement::Single { .. }) && before == after {
        Ok(())
    } else {
        Err(DeliveryError::Conflict)
    }
}

#[async_trait]
impl<S: PrivateObjectStore> PrivateObjectDeliveryPort for PgSelectedSingleDelivery<S> {
    async fn grant_verified_object(
        &self,
        object: &EncryptedObjectRef,
        ttl: Duration,
    ) -> Result<GrantedContent, DeliveryError> {
        // Image objects are immutable SINGLEs with independent membership
        // checks; PACK selection is a chapter-body concern only.
        if object.object.kind != EncryptedObjectKind::Chapter {
            return self.delivery.grant_verified_object(object, ttl).await;
        }
        let before = self.placement(object).await?;
        if !matches!(before, SelectedCipherPlacement::Single { .. }) {
            return Err(DeliveryError::Conflict);
        }
        let grant = self.delivery.grant_verified_object(object, ttl).await?;
        // Never expose the signed URL/DEK on a concurrent switch, including
        // SINGLE -> PACK -> SINGLE (ABA). C/D still recheck live rights.
        require_same_single(before, self.placement(object).await?)?;
        Ok(grant)
    }

    async fn grant_verified_free_edition_asset(
        &self,
        pinned: ChapterVersionRef,
        body: &ObjectId,
        object: &EncryptedObjectRef,
        ttl: Duration,
    ) -> Result<GrantedContent, DeliveryError> {
        self.delivery
            .grant_verified_free_edition_asset(pinned, body, object, ttl)
            .await
    }

    async fn grant_verified_admin_asset(
        &self,
        object: &EncryptedObjectRef,
        ttl: Duration,
    ) -> Result<GrantedContent, DeliveryError> {
        self.delivery.grant_verified_admin_asset(object, ttl).await
    }
}

#[async_trait]
impl<S: PrivateObjectStore> SelectedSingleDeliveryPort for PgSelectedSingleDelivery<S> {
    async fn placement(
        &self,
        object: &EncryptedObjectRef,
    ) -> Result<SelectedCipherPlacement, DeliveryError> {
        PgSelectedSingleDelivery::placement(self, object).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_unchanged_single_generation_may_return_a_grant() {
        let single = SelectedCipherPlacement::Single { generation: 0 };
        let pack = SelectedCipherPlacement::Pack { generation: 1 };
        let restored = SelectedCipherPlacement::Single { generation: 2 };
        assert_eq!(require_same_single(single, single), Ok(()));
        assert_eq!(require_same_single(restored, restored), Ok(()));
        for (before, after) in [
            (pack, pack),
            (single, pack),
            (single, restored),
            (pack, restored),
        ] {
            assert_eq!(
                require_same_single(before, after),
                Err(DeliveryError::Conflict)
            );
        }
    }

    #[test]
    fn identity_must_be_exact_canonical_chapter_aad() {
        let object = ObjectId::parse("a01e4711-2119-48a1-b280-74b38ac1b9a2").unwrap();
        let other = ObjectId::parse("bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb").unwrap();
        let pinned = ChapterVersionRef {
            chapter_id: PositiveId::new(1).unwrap(),
            version_id: PositiveId::new(2).unwrap(),
        };
        let aad = chapter_aad(pinned, &object, &[0x42; 32]);
        assert_eq!(chapter_identity(&aad, &object), Ok(pinned));
        assert_eq!(chapter_identity(&aad, &other), Err(DeliveryError::Invalid));
        let padded = String::from_utf8(aad).unwrap().replace("\n1\n", "\n01\n");
        assert_eq!(
            chapter_identity(padded.as_bytes(), &object),
            Err(DeliveryError::Invalid)
        );
        assert_eq!(
            chapter_identity(&chapter_aad(pinned, &object, &[0; 32]), &object),
            Err(DeliveryError::Invalid)
        );
    }
}
