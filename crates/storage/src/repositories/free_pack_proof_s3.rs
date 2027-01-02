//! DROP-R3b: private full-pack plus sidecar readback for trusted B/G workers.
//!
//! Unlike the frame reader, this bounded full GET is ONLY for offline ingest
//! verification before a PostgreSQL receipt may be created. It never creates
//! any signed URL and must never be wired to the reader HTTP response.

use super::chapter_s3_metrics::{self as metrics, Operation, Scope};
use aws_sdk_s3::Client;
use std::{
    sync::{Arc, OnceLock},
    time::Duration,
};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::{
    domain::provider::StorageError,
    services::{
        bounded_body::read_bounded_body,
        free_chapter::FreeChapterObject,
        free_pack_proof::{
            verify_full_pack, PackProofTarget, VerifiedPack, MAX_PROOF_DECODED_BYTES,
            MAX_PROOF_MEMBERS,
        },
    },
};

// All instances share one active full-readback slot and one waiting place.
// Admit before fetching either object: a queued caller holds no GET bodies.
static FULL_PROOF_SLOTS: OnceLock<ProofSlots> = OnceLock::new();
const PROOF_QUEUE_WAIT: Duration = Duration::from_secs(30);
type ProofPermit = (OwnedSemaphorePermit, OwnedSemaphorePermit);

struct ProofSlots {
    admitted: Arc<Semaphore>,
    active: Arc<Semaphore>,
}

impl ProofSlots {
    fn new() -> Self {
        Self {
            admitted: Arc::new(Semaphore::new(2)),
            active: Arc::new(Semaphore::new(1)),
        }
    }

    async fn admit(&self) -> Result<ProofPermit, StorageError> {
        let admitted = self
            .admitted
            .clone()
            .try_acquire_owned()
            .map_err(|_| StorageError::Unavailable)?;
        let active = tokio::time::timeout(PROOF_QUEUE_WAIT, self.active.clone().acquire_owned())
            .await
            .map_err(|_| StorageError::Unavailable)?
            .map_err(|_| StorageError::Unavailable)?;
        Ok((admitted, active))
    }
}

fn proof_slots() -> &'static ProofSlots {
    FULL_PROOF_SLOTS.get_or_init(ProofSlots::new)
}

async fn run_proof_cpu<T, F>(permit: ProofPermit, work: F) -> Result<T, StorageError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, StorageError> + Send + 'static,
{
    tokio::task::spawn_blocking(move || {
        // Cancellation of a caller cannot release admission while independent
        // hash/decompression verification still executes on a blocking thread.
        let _permit = permit;
        work()
    })
    .await
    .map_err(|_| StorageError::Unavailable)?
}

pub struct S3PackProofStore {
    client: Client,
}

impl S3PackProofStore {
    pub fn new(client: Client) -> Self {
        Self { client }
    }

    pub async fn verify_independent_full_get(
        &self,
        target: &PackProofTarget,
        authoritative_editions: &[FreeChapterObject],
    ) -> Result<VerifiedPack, StorageError> {
        // Validate the *trusted* locator before doing any S3 network I/O.
        // A malformed key or excessive size cannot trigger a full-object GET.
        target.validate()?;
        // Bound the owned authority snapshot before cloning it for the worker.
        // Same Corrupt classification as verify_full_pack; all checks are
        // repeated by that unchanged verifier against the actual GET bytes.
        let decoded_budget = authoritative_editions
            .iter()
            .try_fold(0_u64, |sum, edition| sum.checked_add(edition.size_bytes()));
        if authoritative_editions.is_empty()
            || authoritative_editions.len() > MAX_PROOF_MEMBERS
            || decoded_budget.is_none_or(|total| total > MAX_PROOF_DECODED_BYTES)
        {
            return Err(StorageError::Corrupt);
        }
        let permit = proof_slots().admit().await?;
        let pack = self
            .get_exact(&target.bucket, &target.pack_key, target.pack_bytes)
            .await?;
        let manifest = self
            .get_exact(&target.bucket, &target.manifest_key, target.manifest_bytes)
            .await?;
        let target = target.clone();
        let authoritative_editions = authoritative_editions.to_vec();
        run_proof_cpu(permit, move || {
            verify_full_pack(&target, &authoritative_editions, &pack, &manifest)
        })
        .await
    }

    async fn get_exact(
        &self,
        bucket: &str,
        key: &str,
        expected_bytes: u64,
    ) -> Result<Vec<u8>, StorageError> {
        metrics::request(Scope::FreePack, Operation::Get);
        let response = self
            .client
            .get_object()
            .bucket(bucket)
            .key(key)
            .send()
            .await
            .map_err(|_| StorageError::Unavailable)?;
        if !response
            .content_length()
            .is_some_and(|size| u64::try_from(size) == Ok(expected_bytes))
            || response.content_encoding().is_some()
        {
            return Err(StorageError::Corrupt);
        }
        let bytes = read_bounded_body(response.body.into_async_read(), expected_bytes).await?;
        if bytes.len() as u64 != expected_bytes {
            return Err(StorageError::Corrupt);
        }
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::free_pack_write::prepare_free_pack;

    #[test]
    fn temporary_adapters_share_one_process_wide_proof_budget() {
        assert!(std::ptr::eq(proof_slots(), proof_slots()));
        assert_eq!(proof_slots().active.available_permits(), 1);
        assert_eq!(proof_slots().admitted.available_permits(), 2);
    }

    #[tokio::test(flavor = "current_thread")]
    async fn full_proof_runs_off_executor_and_cancelled_waiter_keeps_slot() {
        let slots = ProofSlots::new();
        let permit = slots.admit().await.unwrap();
        let runtime_thread = std::thread::current().id();
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let task = tokio::spawn(run_proof_cpu(permit, move || {
            let _ = started_tx.send(std::thread::current().id());
            release_rx
                .recv_timeout(Duration::from_secs(10))
                .map_err(|_| StorageError::Unavailable)?;
            Ok(())
        }));
        let worker_thread = tokio::time::timeout(Duration::from_secs(5), started_rx)
            .await
            .unwrap()
            .unwrap();
        assert_ne!(runtime_thread, worker_thread);
        let heartbeat = tokio::time::timeout(
            Duration::from_secs(1),
            tokio::time::sleep(Duration::from_millis(10)),
        )
        .await
        .is_ok();
        assert!(heartbeat);
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());
        assert_eq!(slots.active.available_permits(), 0);
        let waiting = slots.admit();
        tokio::pin!(waiting);
        tokio::select! {
            biased;
            _ = &mut waiting => panic!("second proof admitted while worker still runs"),
            _ = tokio::task::yield_now() => (),
        }
        assert_eq!(slots.admitted.available_permits(), 0);
        assert!(matches!(
            slots.admit().await,
            Err(StorageError::Unavailable)
        ));
        release_tx.send(()).unwrap();
        let permit = tokio::time::timeout(Duration::from_secs(5), &mut waiting)
            .await
            .unwrap()
            .unwrap();
        drop(permit);
        assert!(slots.admit().await.is_ok());
    }

    #[tokio::test(start_paused = true)]
    async fn queued_proof_cancellation_and_timeout_release_admission() {
        let slots = ProofSlots::new();
        let active = slots.admit().await.unwrap();
        {
            let waiting = slots.admit();
            tokio::pin!(waiting);
            tokio::select! {
                biased;
                _ = &mut waiting => panic!("second proof did not wait"),
                _ = tokio::task::yield_now() => (),
            }
            assert_eq!(slots.admitted.available_permits(), 0);
        }
        assert_eq!(slots.admitted.available_permits(), 1);
        assert!(matches!(
            slots.admit().await,
            Err(StorageError::Unavailable)
        ));
        assert_eq!(slots.admitted.available_permits(), 1);
        assert_eq!(slots.active.available_permits(), 0);
        drop(active);
        assert!(slots.admit().await.is_ok());
    }

    #[tokio::test]
    async fn offloaded_verifier_preserves_exact_receipt_and_rejects_bad_readback() {
        let body = "Verified chapter 中文😀".repeat(1000);
        let edition = FreeChapterObject::for_markdown(1, 2, &body).unwrap();
        let prepared = prepare_free_pack(
            "tor-private-proof-ci",
            "private/free-packs/ci/perf-static-proof.zst",
            &[(edition.clone(), body.into_bytes())],
        )
        .unwrap();
        let expected = prepared.receipt().clone();
        let target = prepared.target().clone();
        let pack = prepared.pack_bytes().to_vec();
        let manifest = prepared.manifest_bytes().to_vec();
        let slots = ProofSlots::new();
        let good = run_proof_cpu(slots.admit().await.unwrap(), move || {
            verify_full_pack(&target, &[edition], &pack, &manifest)
        })
        .await
        .unwrap();
        assert_eq!(good.placement_receipt(), expected);

        let target = prepared.target().clone();
        let editions = prepared.editions().to_vec();
        let mut pack = prepared.pack_bytes().to_vec();
        pack[0] ^= 0xff;
        let manifest = prepared.manifest_bytes().to_vec();
        let bad = run_proof_cpu(slots.admit().await.unwrap(), move || {
            verify_full_pack(&target, &editions, &pack, &manifest)
        })
        .await;
        assert!(matches!(bad, Err(StorageError::Corrupt)));
        assert!(slots.admit().await.is_ok());
    }
}
