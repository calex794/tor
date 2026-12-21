//! Best-effort admission for optional read fanout only. No pool checkout,
//! SQL, waiting, global HTTP rejection or inference about another process.
use sqlx::PgPool;
use std::sync::atomic::{AtomicU64, Ordering};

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

pub(crate) fn snapshot(pool: &PgPool) -> PoolPressure {
    PoolPressure {
        size: pool.size(),
        idle: pool.num_idle(),
        maximum: pool.options().get_max_connections(),
        skipped: SKIPPED.load(Ordering::Relaxed),
    }
}

pub(super) fn skip_optional(pool: &PgPool) -> bool {
    if !snapshot(pool).saturated() {
        return false;
    }
    let _ = SKIPPED.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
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

    #[tokio::test]
    async fn a_cold_lazy_pool_is_not_a_saturation_signal() {
        let pool = sqlx::postgres::PgPoolOptions::new()
            .max_connections(2)
            .connect_lazy("postgres://unused@127.0.0.1:1/unused")
            .unwrap();
        assert!(!skip_optional(&pool));
        let state = snapshot(&pool);
        assert_eq!(state.maximum, 2);
        assert_eq!(state.size, 0);
        pool.close().await;
    }
}
