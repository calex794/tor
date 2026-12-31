//! Best-effort admission for optional read fanout only. No pool checkout,
//! SQL, waiting, global HTTP rejection or inference about another process.
use std::sync::atomic::{AtomicU64, Ordering};
use tor_books::repositories::PgCatalog;

static SKIPPED: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug)]
pub(crate) struct PoolPressure {
    pub(crate) size: u32,
    pub(crate) idle: usize,
    pub(crate) maximum: u32,
    pub(crate) skipped: u64,
}

impl PoolPressure {
    fn saturated(self) -> bool {
        self.maximum > 0 && self.size >= self.maximum && self.idle == 0
    }
}

pub(crate) fn snapshot(catalog: &PgCatalog) -> PoolPressure {
    let pool = catalog.pool();
    PoolPressure {
        size: pool.size(),
        idle: pool.num_idle(),
        maximum: pool.options().get_max_connections(),
        skipped: SKIPPED.load(Ordering::Relaxed),
    }
}

pub(super) fn skip_optional(catalog: &PgCatalog) -> bool {
    record_skip(snapshot(catalog), &SKIPPED)
}

fn record_skip(pressure: PoolPressure, skipped: &AtomicU64) -> bool {
    if !pressure.saturated() {
        return false;
    }
    let _ = skipped.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
        Some(n.saturating_add(1))
    });
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_full_pool_without_idle_connections_skips_optional_fanout() {
        let pressure = |size, idle, maximum| PoolPressure {
            size,
            idle,
            maximum,
            skipped: 0,
        };
        assert!(pressure(12, 0, 12).saturated());
        assert!(!pressure(12, 1, 12).saturated());
        assert!(!pressure(11, 0, 12).saturated());
        assert!(!pressure(0, 0, 12).saturated());
        assert!(!pressure(0, 0, 0).saturated());
    }

    #[test]
    fn cold_pool_does_not_count_a_skip_and_saturation_never_wraps() {
        let cold = PoolPressure {
            size: 0,
            idle: 0,
            maximum: 2,
            skipped: 0,
        };
        let counter = AtomicU64::new(u64::MAX - 1);
        assert!(!record_skip(cold, &counter));
        assert_eq!(counter.load(Ordering::Relaxed), u64::MAX - 1);
        let full = PoolPressure { size: 2, ..cold };
        assert!(record_skip(full, &counter));
        assert!(record_skip(full, &counter));
        assert_eq!(counter.load(Ordering::Relaxed), u64::MAX);
    }

    #[tokio::test]
    #[ignore = "requires disposable tor_ci PostgreSQL"]
    async fn perf_01_optional_shelves_pg() {
        use super::super::{configured, select, Period, Visibility};
        use crate::AppState;
        use std::{sync::Arc, time::Duration};
        use tokio::time::{timeout, Instant};

        let url = std::env::var("TEST_DATABASE_URL").unwrap();
        assert!(url.ends_with("@127.0.0.1:5432/tor_ci"));
        let catalog = PgCatalog::connect(&url).await.unwrap();
        let state = AppState {
            books: Arc::new(catalog.clone()),
            postgres: Some(catalog.clone()),
            reader: None,
            search: None,
            team_directory_enabled: false,
            paid_batch_browser_enabled: false,
            paid_reader_browser_enabled: false,
            paid_checkout_browser: false,
            private_admin_reader_enabled: false,
            private_admin_sealed_reader_enabled: false,
            follow_control: None,
            covers: None,
            editorial: None,
            optional_home_shelves: configured(None),
        };
        let pool = catalog.pool();
        let initial = snapshot(&catalog);
        assert!(initial.maximum > 0);
        let mut held = Vec::new();
        for _ in 0..initial.maximum {
            held.push(pool.acquire().await.unwrap());
        }
        assert!(snapshot(&catalog).saturated());
        let start = Instant::now();
        for _ in 0..32 {
            // The real selector must finish in its first poll. A queue
            // checkout or waiting for the fanout deadline would fail here.
            let request = select(&state, None, Period::Week, Visibility::default());
            let result = timeout(Duration::ZERO, request).await.unwrap();
            assert!(result.groups.ids().is_empty());
            assert!(result.completed.is_empty());
            assert_eq!(result.selection_elapsed, Duration::ZERO);
        }
        let elapsed_us = start.elapsed().as_micros();
        let busy = snapshot(&catalog);
        assert_eq!(busy.skipped - initial.skipped, 32);
        drop(held);
        timeout(Duration::from_secs(3), async {
            while snapshot(&catalog).idle == 0 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
        let resumed = select(&state, None, Period::Week, Visibility::default()).await;
        assert!(resumed.selection_elapsed > Duration::ZERO);
        assert_eq!(snapshot(&catalog).skipped, busy.skipped);
        catalog.probe().await.unwrap();
        println!(
            "TOR_HOME_PRESSURE_OK maximum={} skips=32 elapsed_us={elapsed_us} resumed=true",
            busy.maximum
        );
    }
}
