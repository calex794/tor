//! PERF-STATIC-08: ordered, bounded independent SINGLE GETs for offline builds.
//! Never cache a proof across admission, worker execution, cutover or rollback.
use std::collections::HashSet;
use tor_books::repositories::free_pack_sources::ApprovedPackSource;
use tor_storage::{
    domain::provider::StorageError,
    services::{
        free_chapter::{FreeChapterObject, FreeChapterStore},
        free_pack_proof::{MAX_PROOF_DECODED_BYTES, MAX_PROOF_MEMBERS},
    },
};

pub(crate) async fn read_verified_sources(
    store: &impl FreeChapterStore,
    bucket: &str,
    inventory: &[ApprovedPackSource],
) -> Result<Vec<(FreeChapterObject, Vec<u8>)>, StorageError> {
    if inventory.is_empty() || inventory.len() > MAX_PROOF_MEMBERS {
        return Err(StorageError::Invalid);
    }
    let mut total = 0_u64;
    let mut seen = HashSet::with_capacity(inventory.len());
    let mut editions = Vec::with_capacity(inventory.len());
    // Validate the entire bounded inventory before any network call.
    for source in inventory {
        if source.bucket != bucket {
            return Err(StorageError::Conflict);
        }
        let edition = FreeChapterObject::from_metadata(
            source.chapter_id,
            source.version_id,
            source.content_sha256,
            source.size_bytes,
        )?;
        total = total
            .checked_add(edition.size_bytes())
            .ok_or(StorageError::Invalid)?;
        if total > MAX_PROOF_DECODED_BYTES
            || !seen.insert((edition.chapter_id(), edition.version_id()))
        {
            return Err(StorageError::Invalid);
        }
        editions.push(edition);
    }

    // Two in-flight reads per invocation, no detached tasks. A failed
    // pair cancels its sibling and never advances to the next pair.
    // The returned vector retains exact approved frame order.
    let mut result = Vec::with_capacity(editions.len());
    let mut pending = editions.into_iter();
    while let Some(first) = pending.next() {
        if let Some(second) = pending.next() {
            let (a, b) =
                tokio::try_join!(store.get_verified(&first), store.get_verified(&second))?;
            result.push((first, a));
            result.push((second, b));
        } else {
            let bytes = store.get_verified(&first).await?;
            result.push((first, bytes));
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        sync::atomic::{AtomicUsize, Ordering},
        time::Duration,
    };
    use tokio::{sync::Barrier, time::timeout};
    use tor_contracts::paid_delivery::SecretValue;

    struct CountedStore {
        active: AtomicUsize,
        peak: AtomicUsize,
        calls: AtomicUsize,
        pair: Barrier,
        fail_second: bool,
    }

    struct Active<'a>(&'a AtomicUsize);

    impl Drop for Active<'_> {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::SeqCst);
        }
    }

    impl CountedStore {
        fn new(fail_second: bool) -> Self {
            Self {
                active: AtomicUsize::new(0),
                peak: AtomicUsize::new(0),
                calls: AtomicUsize::new(0),
                pair: Barrier::new(2),
                fail_second,
            }
        }
    }

    fn body(version: i64) -> String {
        format!("Version {version}")
    }

    fn inventory() -> Vec<ApprovedPackSource> {
        [2, 1, 3]
            .into_iter()
            .map(|version| {
                let object =
                    FreeChapterObject::for_markdown(version, version, &body(version)).unwrap();
                ApprovedPackSource {
                    chapter_id: object.chapter_id(),
                    version_id: object.version_id(),
                    content_sha256: *object.sha256(),
                    size_bytes: object.size_bytes(),
                    bucket: "private-ci-store".to_owned(),
                }
            })
            .collect()
    }

    #[async_trait::async_trait]
    impl FreeChapterStore for CountedStore {
        async fn put_immutable(&self, _: &FreeChapterObject, _: &[u8]) -> Result<(), StorageError> {
            Err(StorageError::Unavailable)
        }

        async fn get_verified(&self, object: &FreeChapterObject) -> Result<Vec<u8>, StorageError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let active = self.active.fetch_add(1, Ordering::SeqCst) + 1;
            let _guard = Active(&self.active);
            self.peak.fetch_max(active, Ordering::SeqCst);
            if object.version_id() <= 2 {
                self.pair.wait().await;
                if self.fail_second {
                    if object.version_id() == 1 {
                        return Err(StorageError::Corrupt);
                    }
                    std::future::pending::<()>().await;
                }
            }
            Ok(body(object.version_id()).into_bytes())
        }

        async fn presign_verified(
            &self,
            _: &FreeChapterObject,
            _: Duration,
        ) -> Result<SecretValue, StorageError> {
            Err(StorageError::Unavailable)
        }
    }

    #[tokio::test]
    async fn pair_reads_preserve_order_and_bound_overlap() {
        let store = CountedStore::new(false);
        let input = inventory();
        let result = timeout(
            Duration::from_secs(5),
            read_verified_sources(&store, "private-ci-store", &input),
        )
        .await
        .expect("first pair must overlap")
        .unwrap();
        assert_eq!(result.len(), input.len());
        for ((edition, bytes), source) in result.iter().zip(input) {
            assert_eq!(edition.version_id(), source.version_id);
            assert_eq!(bytes, body(source.version_id).as_bytes());
        }
        assert_eq!(store.calls.load(Ordering::SeqCst), 3);
        assert_eq!(store.peak.load(Ordering::SeqCst), 2);
        assert_eq!(store.active.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn failed_pair_cancels_sibling_without_reading_next_member() {
        let store = CountedStore::new(true);
        let input = inventory();
        let result = timeout(
            Duration::from_secs(5),
            read_verified_sources(&store, "private-ci-store", &input),
        )
        .await
        .expect("failed pair must cancel the pending read");
        assert_eq!(result.err(), Some(StorageError::Corrupt));
        assert_eq!(store.calls.load(Ordering::SeqCst), 2);
        assert_eq!(store.active.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn invalid_last_member_rejects_before_any_get() {
        let store = CountedStore::new(false);
        let mut input = inventory();
        input[2].bucket = "wrong-private-bucket".to_owned();
        assert_eq!(
            read_verified_sources(&store, "private-ci-store", &input)
                .await
                .err(),
            Some(StorageError::Conflict)
        );
        assert_eq!(store.calls.load(Ordering::SeqCst), 0);
    }
}
