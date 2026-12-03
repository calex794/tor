//! Prepared FREE client snapshot. No publication or running-client switch.
use super::super::{
    AdminS3Error, PgAdminS3Profiles, PreparedS3Candidate, YANDEX_ENDPOINT, YANDEX_REGION,
};
use super::SelectionError;
use crate::{
    domain::provider::{valid_private_bucket, StorageError},
    repositories::free_chapter_s3::S3FreeChapterStore,
};
use aws_sdk_s3::{
    config::{BehaviorVersion, Credentials, Region},
    Client,
};
use std::sync::Arc;

mod pack;
pub use pack::{BoundFreePackFrameStore, BoundFreePackProofStore, BoundFreePackWriter};
mod slot;
pub use slot::{PreparedFreeS3Identity, PreparedFreeS3Slot};

/// One immutable, fixed-bucket SDK configuration. A request holding an Arc
/// keeps its own generation. No mutable environment, default credential
/// chain, raw client getter, serialization or shared PAID/CDN/staging cache.
/// Preparation alone is not permission to publish or use this snapshot.
pub struct PreparedFreeS3Snapshot {
    review_revision: i64,
    generation: [u8; 12],
    bucket: String,
    client: Client,
}

impl PreparedFreeS3Snapshot {
    fn new(review_revision: i64, candidate: PreparedS3Candidate) -> Result<Self, SelectionError> {
        if review_revision < 2 || !valid_private_bucket(candidate.bucket()) {
            return Err(AdminS3Error::Invalid.into());
        }
        let config = aws_sdk_s3::Config::builder()
            .behavior_version(BehaviorVersion::latest())
            .region(Region::new(YANDEX_REGION))
            .credentials_provider(Credentials::new(
                candidate.access_key_id(),
                candidate.secret_access_key(),
                None,
                None,
                "tor-reviewed-free-yandex",
            ))
            .endpoint_url(YANDEX_ENDPOINT)
            .force_path_style(true)
            .build();
        Ok(Self {
            review_revision,
            generation: candidate.revision(),
            bucket: candidate.bucket().to_owned(),
            client: Client::from_conf(config),
        })
    }

    pub fn review_revision(&self) -> i64 {
        self.review_revision
    }

    pub fn generation(&self) -> [u8; 12] {
        self.generation
    }

    pub fn bucket(&self) -> &str {
        &self.bucket
    }

    /// The adapter can only be constructed for this snapshot's fixed bucket.
    /// No current route or worker uses it; activation remains separately gated.
    pub fn chapter_store(&self) -> Result<S3FreeChapterStore, StorageError> {
        S3FreeChapterStore::new(self.client.clone(), self.bucket.clone())
    }
}

impl PgAdminS3Profiles {
    /// Backend-only staging of an exact reviewed FREE generation. The expected
    /// bucket must come from trusted independent FREE configuration, not the
    /// saved profile or a browser request. No provider request is made.
    pub async fn prepare_free_snapshot(
        &self,
        expected_revision: i64,
        expected_free_bucket: &str,
        expected_generation: [u8; 12],
    ) -> Result<Arc<PreparedFreeS3Snapshot>, SelectionError> {
        if !valid_private_bucket(expected_free_bucket) {
            return Err(AdminS3Error::Invalid.into());
        }
        let candidate = self
            .prepare_reviewed_generation(
                expected_revision,
                expected_free_bucket,
                expected_generation,
            )
            .await?;
        Ok(Arc::new(PreparedFreeS3Snapshot::new(
            expected_revision,
            candidate,
        )?))
    }

    /// Recover a fixed-bucket SDK snapshot from the exact latest durable
    /// authorization, not a later stopped review. It remains prepared only:
    /// the activation controller must recheck the full receipt before use.
    pub async fn prepare_recorded_free_snapshot(
        &self,
        expected_activation_revision: i64,
        expected_review_revision: i64,
        expected_bucket: &str,
        expected_generation: [u8; 12],
    ) -> Result<Arc<PreparedFreeS3Snapshot>, SelectionError> {
        let candidate = self
            .prepare_recorded_free_generation(
                expected_activation_revision,
                expected_review_revision,
                expected_bucket,
                expected_generation,
            )
            .await?;
        Ok(Arc::new(PreparedFreeS3Snapshot::new(
            expected_review_revision,
            candidate,
        )?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repositories::admin_s3_profiles::{decode_candidate, encrypt, ENVELOPE_VERSION};
    use aws_sdk_s3::presigning::PresigningConfig;
    use std::time::Duration;

    pub(super) fn candidate(bucket: &str, access: &str) -> PreparedS3Candidate {
        let key = [7_u8; 32];
        let (nonce, ciphertext) =
            encrypt(&key, bucket, access, "synthetic-only-secret-value").unwrap();
        decode_candidate(
            &key,
            bucket.to_owned(),
            &nonce,
            &ciphertext,
            ENVELOPE_VERSION,
        )
        .unwrap()
    }

    async fn assert_offline_signature(snapshot: &PreparedFreeS3Snapshot, access: &str) {
        let signed = snapshot
            .client
            .get_object()
            .bucket(snapshot.bucket())
            .key("ci-offline-only")
            .presigned(PresigningConfig::expires_in(Duration::from_secs(60)).unwrap())
            .await
            .unwrap();
        let uri = signed.uri().to_string();
        assert!(uri.starts_with(&format!(
            "{YANDEX_ENDPOINT}/{}/ci-offline-only?",
            snapshot.bucket()
        )));
        assert!(uri.contains(&format!("X-Amz-Credential={access}%2F")));
        assert!(uri.contains("%2Fru-central1%2Fs3%2Faws4_request"));
    }

    #[tokio::test]
    async fn old_request_keeps_exact_credentials_after_new_snapshot_is_prepared() {
        let old_candidate = candidate("ci-free-private", "CI_OLD_ACCESS_KEY");
        let old_generation = old_candidate.revision();
        let old = Arc::new(PreparedFreeS3Snapshot::new(2, old_candidate).unwrap());
        let in_flight = Arc::clone(&old);
        let new_candidate = candidate("ci-free-private", "CI_NEW_ACCESS_KEY");
        let new_generation = new_candidate.revision();
        let new = Arc::new(PreparedFreeS3Snapshot::new(3, new_candidate).unwrap());
        drop(old);
        assert_eq!(in_flight.review_revision(), 2);
        assert_eq!(new.review_revision(), 3);
        assert_eq!(in_flight.generation(), old_generation);
        assert_eq!(new.generation(), new_generation);
        assert_ne!(in_flight.generation(), new.generation());
        assert_eq!(in_flight.bucket(), new.bucket());
        assert!(in_flight.chapter_store().is_ok());
        assert!(new.chapter_store().is_ok());
        let ((), ()) = tokio::join!(
            assert_offline_signature(&in_flight, "CI_OLD_ACCESS_KEY"),
            assert_offline_signature(&new, "CI_NEW_ACCESS_KEY")
        );
    }

    #[test]
    fn refuses_non_private_bucket_and_initial_review_revision() {
        for bucket in ["public-ci-bucket", "ci.bucket", "ci--bucket"] {
            let prepared = candidate(bucket, "CI_TEST_ACCESS_KEY");
            assert!(matches!(
                PreparedFreeS3Snapshot::new(2, prepared),
                Err(SelectionError::Profile(AdminS3Error::Invalid))
            ));
        }
        assert!(matches!(
            PreparedFreeS3Snapshot::new(1, candidate("ci-free-private", "CI_TEST_ACCESS_KEY")),
            Err(SelectionError::Profile(AdminS3Error::Invalid))
        ));
    }
}
