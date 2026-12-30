use crate::domain::exposure::ExposureError;
use sqlx::{PgPool, Postgres, Transaction};
use std::time::Duration;

mod checkpoint;
mod lifecycle;
mod read;

#[derive(Clone)]
pub struct PgExposureHealth {
    pub(super) pool: PgPool,
    compact_mode: bool,
}
impl PgExposureHealth {
    pub fn new(pool: PgPool) -> Self {
        Self {
            pool,
            compact_mode: false,
        }
    }

    /// The two collectors share a fencing lease, not completeness evidence.
    #[must_use]
    pub fn with_compact_health(mut self) -> Self {
        self.compact_mode = true;
        self
    }

    fn grace_ms(&self) -> i64 {
        if self.compact_mode {
            932_000
        } else {
            902_000
        }
    }
}
async fn bounded<T>(
    work: impl std::future::Future<Output = Result<T, ExposureError>>,
) -> Result<T, ExposureError> {
    tokio::time::timeout(Duration::from_millis(950), work)
        .await
        .map_err(|_| ExposureError::Unavailable)?
}
async fn settings(tx: &mut Transaction<'_, Postgres>) -> Result<(), ExposureError> {
    sqlx::query("SELECT set_config('statement_timeout','750ms',true),set_config('lock_timeout','75ms',true)")
        .execute(&mut **tx).await?;
    Ok(())
}
