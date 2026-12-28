//! Bucket-bound PACK adapters for one immutable, prepared FREE generation.
use super::PreparedFreeS3Snapshot;
use crate::{
    domain::provider::StorageError,
    repositories::{
        free_pack_proof_s3::S3PackProofStore, free_pack_range_s3::S3PackFrameStore,
        free_pack_write_s3::S3FreePackWriter,
    },
    services::{
        free_chapter::FreeChapterObject,
        free_pack_proof::{PackProofTarget, VerifiedPack},
        free_pack_read::PackFrameStore,
        free_pack_write::PreparedFreePack,
        free_placement::ValidatedPackReference,
    },
};
use async_trait::async_trait;
use std::sync::Arc;

fn require_bucket(snapshot: &PreparedFreeS3Snapshot, bucket: &str) -> Result<(), StorageError> {
    if bucket != snapshot.bucket() {
        return Err(StorageError::Invalid);
    }
    Ok(())
}

/// Separate reader capability: no full PACK GET, PUT or public presigning.
#[derive(Clone)]
pub struct BoundFreePackFrameStore(Arc<PreparedFreeS3Snapshot>);

#[async_trait]
impl PackFrameStore for BoundFreePackFrameStore {
    async fn fetch_frame(&self, frame: &ValidatedPackReference) -> Result<Vec<u8>, StorageError> {
        require_bucket(&self.0, &frame.metadata().bucket)?;
        S3PackFrameStore::new(self.0.client.clone())
            .fetch_frame(frame)
            .await
    }
}

/// Separate publisher capability: preserve conditional writes and readback.
#[derive(Clone)]
pub struct BoundFreePackWriter(Arc<PreparedFreeS3Snapshot>);

impl BoundFreePackWriter {
    pub async fn upload_and_verify(
        &self,
        prepared: &PreparedFreePack,
    ) -> Result<VerifiedPack, StorageError> {
        require_bucket(&self.0, &prepared.target().bucket)?;
        S3FreePackWriter::new(self.0.client.clone())
            .upload_and_verify(prepared)
            .await
    }
}

/// Separate worker capability for independent full PACK and manifest proof.
#[derive(Clone)]
pub struct BoundFreePackProofStore(Arc<PreparedFreeS3Snapshot>);

impl BoundFreePackProofStore {
    pub async fn verify_independent_full_get(
        &self,
        target: &PackProofTarget,
        authoritative_editions: &[FreeChapterObject],
    ) -> Result<VerifiedPack, StorageError> {
        require_bucket(&self.0, &target.bucket)?;
        S3PackProofStore::new(self.0.client.clone())
            .verify_independent_full_get(target, authoritative_editions)
            .await
    }
}

impl PreparedFreeS3Snapshot {
    pub fn pack_frame_store(self: &Arc<Self>) -> BoundFreePackFrameStore {
        BoundFreePackFrameStore(Arc::clone(self))
    }

    pub fn pack_writer(self: &Arc<Self>) -> BoundFreePackWriter {
        BoundFreePackWriter(Arc::clone(self))
    }

    pub fn pack_proof_store(self: &Arc<Self>) -> BoundFreePackProofStore {
        BoundFreePackProofStore(Arc::clone(self))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::{free_pack_proof::verify_full_pack, free_pack_write::prepare_free_pack};

    fn snapshot() -> Arc<PreparedFreeS3Snapshot> {
        Arc::new(
            PreparedFreeS3Snapshot::new(
                2,
                super::super::tests::candidate("ci-free-private", "CI_TEST_ACCESS_KEY"),
            )
            .unwrap(),
        )
    }

    fn pack(bucket: &str) -> PreparedFreePack {
        let text = "one isolated FREE edition";
        let edition = FreeChapterObject::for_markdown(10, 20, text).unwrap();
        prepare_free_pack(
            bucket,
            "private/free-packs/ci/snapshot-boundary.zst",
            &[(edition, text.as_bytes().to_vec())],
        )
        .unwrap()
    }

    #[tokio::test]
    async fn every_pack_capability_rejects_another_valid_bucket_before_io() {
        let snapshot = snapshot();
        let other = pack("ci-other-private");
        let verified = verify_full_pack(
            other.target(),
            other.editions(),
            other.pack_bytes(),
            other.manifest_bytes(),
        )
        .unwrap();
        let reader = snapshot.pack_frame_store();
        let writer = snapshot.pack_writer();
        let proof = snapshot.pack_proof_store();
        assert_eq!(
            reader.fetch_frame(&verified.frames()[0]).await.err(),
            Some(StorageError::Invalid)
        );
        assert_eq!(
            writer.upload_and_verify(&other).await.err(),
            Some(StorageError::Invalid)
        );
        assert_eq!(
            proof
                .verify_independent_full_get(other.target(), other.editions())
                .await
                .err(),
            Some(StorageError::Invalid)
        );
    }

    #[test]
    fn all_pack_capabilities_pin_the_same_snapshot_until_they_are_dropped() {
        let snapshot = snapshot();
        let weak = Arc::downgrade(&snapshot);
        let reader = snapshot.pack_frame_store();
        let writer = snapshot.pack_writer();
        let proof = snapshot.pack_proof_store();
        assert!(Arc::ptr_eq(&reader.0, &writer.0));
        assert!(Arc::ptr_eq(&writer.0, &proof.0));
        let own = pack(snapshot.bucket());
        assert_eq!(require_bucket(&reader.0, &own.target().bucket), Ok(()));
        drop(snapshot);
        drop(reader);
        drop(writer);
        assert!(weak.upgrade().is_some());
        drop(proof);
        assert!(weak.upgrade().is_none());
    }
}
