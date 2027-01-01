//! DIRECT-06a: bounded, process-local HEAD evidence for immutable SINGLE
//! objects. Never caches a grant, key, entitlement, placement or body.
use super::chapter_s3_metrics::{cache_event, CacheEvent, Scope};
use crate::domain::provider::StorageError;
use std::{
    collections::{hash_map::DefaultHasher, HashMap},
    future::Future,
    hash::{Hash, Hasher},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::{
    sync::{Mutex as AsyncMutex, Semaphore, SemaphorePermit},
    time::Instant,
};

const SHARDS: usize = 64;
const SHARD_CAPACITY: usize = 64;
const POSITIVE_TTL: Duration = Duration::from_secs(60);
const FAILURE_TTL: Duration = Duration::from_secs(2);
const HEAD_TIMEOUT: Duration = Duration::from_secs(10);
// Initial per-cache technical bounds, not a financial or distributed quota.
const MAX_HEAD_IN_FLIGHT: usize = 16;
const HEADS_PER_SECOND: u128 = 32;
const HEAD_BURST: u128 = 64;
const TOKEN: u128 = 1_000_000_000;

struct Tokens {
    at: Instant,
    credit: u128,
}

struct HeadBudget {
    slots: Semaphore,
    tokens: Mutex<Tokens>,
}

impl HeadBudget {
    fn new() -> Self {
        Self {
            slots: Semaphore::new(MAX_HEAD_IN_FLIGHT),
            tokens: Mutex::new(Tokens {
                at: Instant::now(),
                credit: HEAD_BURST * TOKEN,
            }),
        }
    }

    fn admit(&self) -> Result<SemaphorePermit<'_>, StorageError> {
        let permit = self
            .slots
            .try_acquire()
            .map_err(|_| StorageError::Unavailable)?;
        let mut tokens = self.tokens.lock().map_err(|_| StorageError::Unavailable)?;
        let now = Instant::now();
        let refill = now
            .saturating_duration_since(tokens.at)
            .as_nanos()
            .saturating_mul(HEADS_PER_SECOND);
        tokens.credit = tokens.credit.saturating_add(refill).min(HEAD_BURST * TOKEN);
        tokens.at = now;
        if tokens.credit < TOKEN {
            return Err(StorageError::Unavailable);
        }
        tokens.credit -= TOKEN;
        Ok(permit)
    }
}

/// One cache belongs to one fixed bucket, SDK configuration and namespace.
/// The entire immutable identity, not merely the object key, must match.
#[derive(Clone, Eq, Hash, PartialEq)]
pub(crate) struct MetadataKey {
    pub key: String,
    pub size: u64,
    pub digest: [u8; 32],
}

#[derive(Clone, Copy)]
struct Evidence {
    expires: Instant,
    result: Result<(), StorageError>,
}

type Entry = Arc<AsyncMutex<Option<Evidence>>>;
type Shard = Mutex<HashMap<MetadataKey, Entry>>;

/// Counts logical probes (SDK retries are not counted), hits including
/// failed evidence, and local saturation. No object keys or user labels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PresignMetadataStats {
    pub head_probes: u64,
    pub cache_hits: u64,
    pub failed_probes: u64,
    pub saturated: u64,
    pub budget_rejected: u64,
}

pub(crate) struct PresignMetadataCache {
    shards: Vec<Shard>,
    scope: Scope,
    budget: HeadBudget,
    head_probes: AtomicU64,
    cache_hits: AtomicU64,
    failed_probes: AtomicU64,
    saturated: AtomicU64,
    budget_rejected: AtomicU64,
}

impl PresignMetadataCache {
    pub fn new(scope: Scope) -> Self {
        Self {
            shards: (0..SHARDS).map(|_| Mutex::new(HashMap::new())).collect(),
            scope,
            budget: HeadBudget::new(),
            head_probes: AtomicU64::new(0),
            cache_hits: AtomicU64::new(0),
            failed_probes: AtomicU64::new(0),
            saturated: AtomicU64::new(0),
            budget_rejected: AtomicU64::new(0),
        }
    }

    pub fn stats(&self) -> PresignMetadataStats {
        PresignMetadataStats {
            head_probes: self.head_probes.load(Ordering::Relaxed),
            cache_hits: self.cache_hits.load(Ordering::Relaxed),
            failed_probes: self.failed_probes.load(Ordering::Relaxed),
            saturated: self.saturated.load(Ordering::Relaxed),
            budget_rejected: self.budget_rejected.load(Ordering::Relaxed),
        }
    }

    fn shard(&self, key: &MetadataKey) -> &Shard {
        let mut hash = DefaultHasher::new();
        key.hash(&mut hash);
        &self.shards[(hash.finish() % SHARDS as u64) as usize]
    }

    fn entry(&self, key: MetadataKey) -> Result<Entry, StorageError> {
        let mut entries = self
            .shard(&key)
            .lock()
            .map_err(|_| StorageError::Unavailable)?;
        if let Some(entry) = entries.get(&key) {
            return Ok(entry.clone());
        }
        if entries.len() >= SHARD_CAPACITY {
            // Evict only idle entries. In-flight probes and their waiters
            // keep their per-key lock even under an unrelated key flood.
            let idle = entries
                .iter()
                .find(|(_, value)| Arc::strong_count(value) == 1)
                .map(|(key, _)| key.clone());
            let Some(idle) = idle else {
                self.saturated.fetch_add(1, Ordering::Relaxed);
                cache_event(self.scope, CacheEvent::Saturated);
                return Err(StorageError::Unavailable);
            };
            entries.remove(&idle);
        }
        let entry = Arc::new(AsyncMutex::new(None));
        entries.insert(key, entry.clone());
        Ok(entry)
    }

    pub async fn verify<F, Fut>(&self, key: MetadataKey, head: F) -> Result<(), StorageError>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<bool, StorageError>>,
    {
        let entry = self.entry(key)?;
        // Only this exact identity is serialized; never hold the shard map
        // lock across a remote call. Cancellation releases the entry lock.
        let mut evidence = entry.lock().await;
        let started = Instant::now();
        if let Some(previous) = *evidence {
            if started < previous.expires {
                self.cache_hits.fetch_add(1, Ordering::Relaxed);
                cache_event(self.scope, CacheEvent::Hit);
                return previous.result;
            }
        }
        // Never preserve expired success through a failure or cancellation.
        *evidence = None;
        // Warm evidence is admitted above. Do not queue distinct cold keys
        // behind an unbounded global provider admission wait.
        let _slot = match self.budget.admit() {
            Ok(slot) => slot,
            Err(error) => {
                self.budget_rejected.fetch_add(1, Ordering::Relaxed);
                cache_event(self.scope, CacheEvent::BudgetRejected);
                return Err(error);
            }
        };
        self.head_probes.fetch_add(1, Ordering::Relaxed);
        cache_event(self.scope, CacheEvent::Probe);
        let result = tokio::time::timeout(HEAD_TIMEOUT, head())
            .await
            .unwrap_or(Err(StorageError::Unavailable))
            .and_then(|matches| {
                if matches {
                    Ok(())
                } else {
                    Err(StorageError::Corrupt)
                }
            });
        let expires = if result.is_ok() {
            started + POSITIVE_TTL
        } else {
            // Short fail-closed cooldown coalesces an outage, not access.
            self.failed_probes.fetch_add(1, Ordering::Relaxed);
            cache_event(self.scope, CacheEvent::Failed);
            Instant::now() + FAILURE_TTL
        };
        *evidence = Some(Evidence { expires, result });
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(n: usize) -> MetadataKey {
        MetadataKey {
            key: format!("private/test/{n}"),
            size: 20,
            digest: [1; 32],
        }
    }

    #[tokio::test(start_paused = true)]
    async fn concurrent_success_is_one_probe_and_ttl_is_not_sliding() {
        let cache = Arc::new(PresignMetadataCache::new(Scope::FreeSingle));
        let mut jobs = Vec::new();
        for _ in 0..100 {
            let cache = cache.clone();
            jobs.push(tokio::spawn(async move {
                cache
                    .verify(key(1), || async {
                        tokio::time::sleep(Duration::from_secs(1)).await;
                        Ok(true)
                    })
                    .await
            }));
        }
        for job in jobs {
            assert_eq!(job.await.unwrap(), Ok(()));
        }
        assert_eq!(cache.stats().head_probes, 1);
        assert_eq!(cache.stats().cache_hits, 99);
        tokio::time::advance(Duration::from_secs(58)).await;
        assert_eq!(
            cache.verify(key(1), || async { panic!("warm HEAD") }).await,
            Ok(())
        );
        tokio::time::advance(Duration::from_secs(1)).await;
        assert_eq!(
            cache.verify(key(1), || async { Ok(false) }).await,
            Err(StorageError::Corrupt)
        );
        assert_eq!(cache.stats().head_probes, 2);
    }

    #[tokio::test(start_paused = true)]
    async fn exact_identity_and_short_failure_cooldown() {
        let cache = PresignMetadataCache::new(Scope::FreeSingle);
        assert_eq!(cache.verify(key(1), || async { Ok(true) }).await, Ok(()));
        let mut changed = key(1);
        changed.digest = [2; 32];
        assert_eq!(
            cache.verify(changed.clone(), || async { Ok(false) }).await,
            Err(StorageError::Corrupt)
        );
        assert_eq!(
            cache
                .verify(changed.clone(), || async { panic!("failure cooldown") })
                .await,
            Err(StorageError::Corrupt)
        );
        tokio::time::advance(FAILURE_TTL).await;
        assert_eq!(
            cache
                .verify(changed, || async {
                    tokio::time::sleep(HEAD_TIMEOUT + Duration::from_secs(1)).await;
                    Ok(true)
                })
                .await,
            Err(StorageError::Unavailable)
        );
        assert_eq!(cache.stats().head_probes, 3);
        assert_eq!(cache.stats().failed_probes, 2);
        let mut different_size = key(1);
        different_size.size = 21;
        assert_eq!(
            cache.verify(different_size, || async { Ok(false) }).await,
            Err(StorageError::Corrupt)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn cold_burst_is_bounded_but_warm_keys_still_work() {
        let cache = PresignMetadataCache::new(Scope::FreeSingle);
        for n in 0..HEAD_BURST as usize {
            assert_eq!(cache.verify(key(n), || async { Ok(true) }).await, Ok(()));
        }
        let cold = key(999);
        assert_eq!(
            cache
                .verify(cold.clone(), || async { panic!("over budget HEAD") })
                .await,
            Err(StorageError::Unavailable)
        );
        assert_eq!(
            cache.verify(key(0), || async { panic!("warm HEAD") }).await,
            Ok(())
        );
        tokio::time::advance(Duration::from_micros(31_250)).await;
        assert_eq!(cache.verify(cold, || async { Ok(true) }).await, Ok(()));
        assert_eq!(cache.stats().head_probes, 65);
        assert_eq!(cache.stats().budget_rejected, 1);
    }

    #[tokio::test(start_paused = true)]
    async fn concurrent_cold_work_is_bounded() {
        let cache = PresignMetadataCache::new(Scope::EncryptedSingle);
        let held = cache
            .budget
            .slots
            .try_acquire_many(MAX_HEAD_IN_FLIGHT as u32)
            .unwrap();
        assert_eq!(
            cache
                .verify(key(1), || async { panic!("saturated HEAD") })
                .await,
            Err(StorageError::Unavailable)
        );
        assert_eq!(cache.stats().head_probes, 0);
        drop(held);
        assert_eq!(cache.verify(key(1), || async { Ok(true) }).await, Ok(()));
        assert_eq!(cache.stats().head_probes, 1);
        assert_eq!(cache.stats().budget_rejected, 1);
    }

    #[test]
    fn memory_is_bounded_and_inflight_entries_are_not_evicted() {
        let cache = PresignMetadataCache::new(Scope::FreeSingle);
        let wanted = cache.shard(&key(0)) as *const Shard;
        let mut held = Vec::new();
        let mut n = 0;
        while held.len() < SHARD_CAPACITY {
            let next = key(n);
            n += 1;
            if std::ptr::eq(cache.shard(&next), wanted) {
                held.push(cache.entry(next).unwrap());
            }
        }
        loop {
            let next = key(n);
            n += 1;
            if std::ptr::eq(cache.shard(&next), wanted) {
                assert!(matches!(
                    cache.entry(next.clone()),
                    Err(StorageError::Unavailable)
                ));
                assert_eq!(cache.stats().saturated, 1);
                drop(held.pop());
                assert!(cache.entry(next).is_ok());
                break;
            }
        }
        for n in 10_000..20_000 {
            let _ = cache.entry(key(n));
        }
        assert!(cache
            .shards
            .iter()
            .all(|shard| shard.lock().unwrap().len() <= SHARD_CAPACITY));
    }
}
