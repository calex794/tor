//! DIRECT-06b: process-local logical S3 SDK calls, not billing or browser GETs.
use std::{
    fmt::Write,
    sync::atomic::{AtomicU64, Ordering},
};

#[derive(Clone, Copy)]
pub(crate) enum Scope {
    FreeSingle,
    EncryptedSingle,
    FreePack,
    EncryptedPack,
}

impl Scope {
    const ALL: [Self; 4] = [
        Self::FreeSingle,
        Self::EncryptedSingle,
        Self::FreePack,
        Self::EncryptedPack,
    ];

    const fn label(self) -> &'static str {
        match self {
            Self::FreeSingle => "free_single",
            Self::EncryptedSingle => "encrypted_single",
            Self::FreePack => "free_pack",
            Self::EncryptedPack => "encrypted_pack",
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Operation {
    Head,
    Get,
    RangeGet,
    Put,
    List,
    Delete,
}

impl Operation {
    const ALL: [Self; 6] = [
        Self::Head,
        Self::Get,
        Self::RangeGet,
        Self::Put,
        Self::List,
        Self::Delete,
    ];

    const fn label(self) -> &'static str {
        match self {
            Self::Head => "head",
            Self::Get => "get",
            Self::RangeGet => "range_get",
            Self::Put => "put",
            Self::List => "list",
            Self::Delete => "delete",
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum CacheEvent {
    Probe,
    Hit,
    Failed,
    Saturated,
    BudgetRejected,
}

impl CacheEvent {
    const ALL: [Self; 5] = [
        Self::Probe,
        Self::Hit,
        Self::Failed,
        Self::Saturated,
        Self::BudgetRejected,
    ];

    const fn label(self) -> &'static str {
        match self {
            Self::Probe => "probe",
            Self::Hit => "hit",
            Self::Failed => "failed",
            Self::Saturated => "saturated",
            Self::BudgetRejected => "budget_rejected",
        }
    }
}

struct Counters {
    operations: [AtomicU64; Operation::ALL.len()],
    cache: [AtomicU64; CacheEvent::ALL.len()],
    verified_bytes: AtomicU64,
}

impl Counters {
    const fn new() -> Self {
        Self {
            operations: [const { AtomicU64::new(0) }; Operation::ALL.len()],
            cache: [const { AtomicU64::new(0) }; CacheEvent::ALL.len()],
            verified_bytes: AtomicU64::new(0),
        }
    }
}

static COUNTERS: [Counters; Scope::ALL.len()] = [const { Counters::new() }; Scope::ALL.len()];

pub(crate) fn request(scope: Scope, operation: Operation) {
    COUNTERS[scope as usize].operations[operation as usize].fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn cache_event(scope: Scope, event: CacheEvent) {
    COUNTERS[scope as usize].cache[event as usize].fetch_add(1, Ordering::Relaxed);
}

pub(crate) fn verified_bytes(scope: Scope, bytes: u64) {
    COUNTERS[scope as usize]
        .verified_bytes
        .fetch_add(bytes, Ordering::Relaxed);
}

/// Called by the protected metrics endpoint. Cumulative since process start.
/// No identity, object key, bucket name, capability, or content labels.
pub fn append_prometheus(text: &mut String) {
    text.push_str("# HELP tor_chapter_s3_sdk_calls_total Logical SDK calls in instrumented chapter adapters, excluding retries and browser traffic.\n# TYPE tor_chapter_s3_sdk_calls_total counter\n");
    for scope in Scope::ALL {
        for operation in Operation::ALL {
            writeln!(
                text,
                "tor_chapter_s3_sdk_calls_total{{scope=\"{}\",operation=\"{}\"}} {}",
                scope.label(),
                operation.label(),
                COUNTERS[scope as usize].operations[operation as usize].load(Ordering::Relaxed)
            )
            .expect("String");
        }
    }
    text.push_str("# HELP tor_chapter_s3_verified_read_bytes_total Accepted bytes in instrumented server SINGLE and frame reads, not billed traffic.\n# TYPE tor_chapter_s3_verified_read_bytes_total counter\n");
    for scope in Scope::ALL {
        writeln!(
            text,
            "tor_chapter_s3_verified_read_bytes_total{{scope=\"{}\"}} {}",
            scope.label(),
            COUNTERS[scope as usize]
                .verified_bytes
                .load(Ordering::Relaxed)
        )
        .expect("String");
    }
    text.push_str("# HELP tor_direct_presign_cache_total Direct reader metadata-cache events, not successful downloads.\n# TYPE tor_direct_presign_cache_total counter\n");
    for scope in [Scope::FreeSingle, Scope::EncryptedSingle] {
        for event in CacheEvent::ALL {
            writeln!(
                text,
                "tor_direct_presign_cache_total{{scope=\"{}\",event=\"{}\"}} {}",
                scope.label(),
                event.label(),
                COUNTERS[scope as usize].cache[event as usize].load(Ordering::Relaxed)
            )
            .expect("String");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_fixed_series_are_exported() {
        request(Scope::FreePack, Operation::RangeGet);
        cache_event(Scope::FreeSingle, CacheEvent::Hit);
        verified_bytes(Scope::EncryptedPack, 42);
        let mut text = String::new();
        append_prometheus(&mut text);
        assert_eq!(text.matches("tor_chapter_s3_sdk_calls_total{").count(), 24);
        assert_eq!(
            text.matches("tor_chapter_s3_verified_read_bytes_total{")
                .count(),
            4
        );
        assert_eq!(text.matches("tor_direct_presign_cache_total{").count(), 10);
        assert!(text.contains("scope=\"free_pack\",operation=\"range_get\""));
        assert!(!text.contains("object_key"));
        assert!(!text.contains("user_id"));
    }
}
