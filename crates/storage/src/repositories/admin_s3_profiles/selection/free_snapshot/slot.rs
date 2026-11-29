//! Process-local CAS for prepared snapshots only. No activation authority.
use super::PreparedFreeS3Snapshot;
use crate::domain::provider::{valid_private_bucket, StorageError};
use std::sync::{Arc, RwLock};

/// Non-secret identity. A rollback to a previous nonce still needs a newer
/// review revision; comparing just the nonce would admit an ABA race.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PreparedFreeS3Identity {
    pub review_revision: i64,
    pub generation: [u8; 12],
}

impl PreparedFreeS3Snapshot {
    pub fn identity(&self) -> PreparedFreeS3Identity {
        PreparedFreeS3Identity {
            review_revision: self.review_revision(),
            generation: self.generation(),
        }
    }
}

/// A stopped, fixed-bucket slot. Not a durable active-generation pointer.
/// A later authorized activation controller must separately verify durable
/// identity, provider evidence and retirement policy. No runtime consumer
/// may interpret this local slot as an authorization or recovery receipt.
pub struct PreparedFreeS3Slot {
    bucket: String,
    current: RwLock<Option<Arc<PreparedFreeS3Snapshot>>>,
}

impl PreparedFreeS3Slot {
    pub fn new(expected_bucket: &str) -> Result<Self, StorageError> {
        if !valid_private_bucket(expected_bucket) {
            return Err(StorageError::Invalid);
        }
        Ok(Self {
            bucket: expected_bucket.to_owned(),
            current: RwLock::new(None),
        })
    }

    /// Take one coherent Arc, then release the lock before any operation.
    /// Empty and poisoned slots never fall back to another client.
    pub fn acquire(&self) -> Result<Option<Arc<PreparedFreeS3Snapshot>>, StorageError> {
        let current = self.current.read().map_err(|_| StorageError::Unavailable)?;
        Ok(current.as_ref().map(Arc::clone))
    }

    /// Compare the full identity under the same lock as replacement. A
    /// duplicate, stale caller or nonmonotonic review is a conflict. An
    /// old generation can be restored only with a strictly newer revision.
    /// All SDK construction is completed by the caller before entering.
    pub fn replace_prepared(
        &self,
        expected: Option<PreparedFreeS3Identity>,
        next: Arc<PreparedFreeS3Snapshot>,
    ) -> Result<(), StorageError> {
        if next.bucket() != self.bucket {
            return Err(StorageError::Invalid);
        }
        let mut current = self
            .current
            .write()
            .map_err(|_| StorageError::Unavailable)?;
        let observed = current.as_deref().map(PreparedFreeS3Snapshot::identity);
        if observed != expected
            || observed.is_some_and(|id| next.review_revision() <= id.review_revision)
        {
            return Err(StorageError::Conflict);
        }
        let retired = current.replace(next);
        drop(current);
        // No destructor work or network I/O under the publication lock.
        drop(retired);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{panic::AssertUnwindSafe, sync::Barrier, thread};

    const BUCKET: &str = "ci-free-private";

    fn snapshot(revision: i64, bucket: &str, access: &str) -> Arc<PreparedFreeS3Snapshot> {
        Arc::new(
            PreparedFreeS3Snapshot::new(
                revision,
                super::super::tests::candidate(bucket, access),
            )
            .unwrap(),
        )
    }

    #[test]
    fn slot_rejects_wrong_bucket_stale_and_nonmonotonic_identity() {
        assert!(matches!(
            PreparedFreeS3Slot::new("public-ci-bucket"),
            Err(StorageError::Invalid)
        ));
        let slot = PreparedFreeS3Slot::new(BUCKET).unwrap();
        let first = snapshot(2, BUCKET, "CI_FIRST_ACCESS");
        let other = snapshot(3, "ci-other-private", "CI_OTHER_ACCESS");
        assert!(slot.acquire().unwrap().is_none());
        assert_eq!(
            slot.replace_prepared(Some(first.identity()), Arc::clone(&first)),
            Err(StorageError::Conflict)
        );
        assert_eq!(slot.replace_prepared(None, other), Err(StorageError::Invalid));
        assert!(slot.acquire().unwrap().is_none());
        slot.replace_prepared(None, Arc::clone(&first)).unwrap();
        let stale = PreparedFreeS3Identity {
            review_revision: 2,
            generation: [0; 12],
        };
        let next = snapshot(3, BUCKET, "CI_NEXT_ACCESS");
        assert_eq!(
            slot.replace_prepared(Some(stale), Arc::clone(&next)),
            Err(StorageError::Conflict)
        );
        assert_eq!(
            slot.replace_prepared(None, Arc::clone(&next)),
            Err(StorageError::Conflict)
        );
        assert_eq!(
            slot.replace_prepared(Some(first.identity()), Arc::clone(&first)),
            Err(StorageError::Conflict)
        );
        assert!(Arc::ptr_eq(&slot.acquire().unwrap().unwrap(), &first));
        slot.replace_prepared(Some(first.identity()), Arc::clone(&next))
            .unwrap();
        assert_eq!(
            slot.replace_prepared(Some(next.identity()), first),
            Err(StorageError::Conflict)
        );
        assert!(Arc::ptr_eq(&slot.acquire().unwrap().unwrap(), &next));
    }

    #[test]
    fn slot_concurrent_writers_only_one_cas_wins() {
        let slot = Arc::new(PreparedFreeS3Slot::new(BUCKET).unwrap());
        let initial = snapshot(2, BUCKET, "CI_INITIAL_ACCESS");
        let expected = initial.identity();
        slot.replace_prepared(None, initial).unwrap();
        let barrier = Arc::new(Barrier::new(3));
        let spawn = |next: Arc<PreparedFreeS3Snapshot>| {
            let slot = Arc::clone(&slot);
            let barrier = Arc::clone(&barrier);
            thread::spawn(move || {
                barrier.wait();
                let id = next.identity();
                (id, slot.replace_prepared(Some(expected), next))
            })
        };
        let left = spawn(snapshot(3, BUCKET, "CI_LEFT_ACCESS"));
        let right = spawn(snapshot(3, BUCKET, "CI_RIGHT_ACCESS"));
        barrier.wait();
        let outcomes = [left.join().unwrap(), right.join().unwrap()];
        assert_eq!(outcomes.iter().filter(|(_, r)| r.is_ok()).count(), 1);
        assert_eq!(
            outcomes
                .iter()
                .filter(|(_, r)| *r == Err(StorageError::Conflict))
                .count(),
            1
        );
        let current = slot.acquire().unwrap().unwrap().identity();
        assert!(outcomes
            .iter()
            .any(|(id, result)| *id == current && result.is_ok()));
    }

    #[test]
    fn slot_rotation_rollback_preserves_old_request_and_rejects_aba() {
        let slot = PreparedFreeS3Slot::new(BUCKET).unwrap();
        let first = snapshot(2, BUCKET, "CI_FIRST_ACCESS");
        let original_id = first.identity();
        let weak = Arc::downgrade(&first);
        slot.replace_prepared(None, first).unwrap();
        let in_flight = slot.acquire().unwrap().unwrap();
        let second = snapshot(3, BUCKET, "CI_SECOND_ACCESS");
        let second_id = second.identity();
        slot.replace_prepared(Some(original_id), second).unwrap();
        assert_eq!(in_flight.identity(), original_id);
        assert!(weak.upgrade().is_some());

        // Test-only equivalent of preparing the same immutable credentials
        // after PG records a new rollback review. Never reuse the revision.
        let restored = Arc::new(PreparedFreeS3Snapshot {
            review_revision: 4,
            generation: in_flight.generation(),
            bucket: in_flight.bucket().to_owned(),
            client: in_flight.client.clone(),
        });
        let restored_id = restored.identity();
        slot.replace_prepared(Some(second_id), restored).unwrap();
        let future = snapshot(5, BUCKET, "CI_FUTURE_ACCESS");
        assert_eq!(
            slot.replace_prepared(Some(original_id), future),
            Err(StorageError::Conflict)
        );
        assert_eq!(restored_id.generation, original_id.generation);
        assert_ne!(restored_id, original_id);
        assert_eq!(slot.acquire().unwrap().unwrap().identity(), restored_id);
        assert_eq!(in_flight.identity(), original_id);
        drop(in_flight);
        assert!(weak.upgrade().is_none());
    }

    #[test]
    fn slot_poison_fails_closed_without_recovery_or_fallback() {
        let slot = PreparedFreeS3Slot::new(BUCKET).unwrap();
        let result = std::panic::catch_unwind(AssertUnwindSafe(|| {
            let _guard = slot.current.write().unwrap();
            panic!("synthetic slot poison");
        }));
        assert!(result.is_err());
        assert!(matches!(slot.acquire(), Err(StorageError::Unavailable)));
        assert_eq!(
            slot.replace_prepared(None, snapshot(2, BUCKET, "CI_TEST_ACCESS")),
            Err(StorageError::Unavailable)
        );
    }
}
