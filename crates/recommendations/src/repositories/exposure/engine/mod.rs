//! FLOW-ENGINE journal owner. No HTTP or runtime switch here.
use super::write::epoch_fence;
use crate::domain::{
    exposure::{Counts, ExposureError},
    flow_engine::{
        manifest,
        projection::{self, Masks},
        wire,
        witness::{Keyring, Tag, Witness},
    },
};
use sqlx::{postgres::PgRow, PgPool, Postgres, Row, Transaction};
use std::sync::atomic::{AtomicU8, Ordering};
use tor_contracts::exposure::CardObservation;

mod admission;
mod cohort;
mod cohort_read;
pub use cohort_read::ShadowCohortSummary;
mod comparison;
pub use comparison::ShadowHourComparison;
mod discovery;
pub use discovery::{DiscoveryCohortCounts, DiscoveryCohortRow, DiscoveryHour};
mod editorial;
mod heartbeat;
mod project;
mod quiescent;
mod retention;
mod rollup;

/// Numeric, request-local progress of optional disposable CI diagnostics.
#[derive(Default)]
pub struct RegistrationProbe(AtomicU8);

impl RegistrationProbe {
    fn mark(probe: Option<&Self>, phase: u8) {
        if let Some(probe) = probe {
            probe.0.store(phase, Ordering::Relaxed);
        }
    }

    pub fn phase(&self) -> &'static str {
        match self.0.load(Ordering::Relaxed) {
            1 => "pool_acquire",
            11 => "begin_transaction",
            2 => "transaction_setup",
            3 => "epoch_start",
            4 => "eligibility",
            5 => "placement",
            6 => "page_insert",
            7 => "capacity",
            8 => "legacy_links",
            9 => "epoch_close",
            10 => "commit",
            _ => "validation",
        }
    }
}

#[derive(Clone)]
pub struct PgFlowEngine {
    pool: PgPool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EngineReceipt {
    Stored(Masks),
    Existing(Masks),
    Conflict,
}

struct Page {
    witness: Witness,
    cards: usize,
    shard: i16,
    pending: i16,
    ordinal: i16,
    registered: bool,
    masks: Masks,
    heartbeat_mask: i32,
}

const PAGE_COLUMNS: &str = "digest,key_id,nonce,issued_ms,expires_ms,manifest,cards,shard,pending_count,last_ordinal,opportunities_applied,rendered,viewed,clicked,heartbeat_mask";

impl PgFlowEngine {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }

    async fn transaction(&self) -> Result<Transaction<'_, Postgres>, ExposureError> {
        self.transaction_probed(None).await
    }

    async fn transaction_probed(
        &self,
        probe: Option<&RegistrationProbe>,
    ) -> Result<Transaction<'_, Postgres>, ExposureError> {
        let mut tx = if probe.is_some() {
            RegistrationProbe::mark(probe, 1);
            let conn = self.pool.acquire().await?;
            RegistrationProbe::mark(probe, 11);
            Transaction::begin(conn, None).await?
        } else {
            self.pool.begin().await?
        };
        RegistrationProbe::mark(probe, 2);
        sqlx::query("SELECT set_config('statement_timeout','500ms',true),set_config('lock_timeout','50ms',true)")
            .execute(&mut *tx).await?;
        Ok(tx)
    }
}

async fn clock(tx: &mut Transaction<'_, Postgres>) -> Result<i64, ExposureError> {
    Ok(
        sqlx::query_scalar("SELECT floor(extract(epoch FROM clock_timestamp())*1000)::bigint")
            .fetch_one(&mut **tx)
            .await?,
    )
}

fn fixed<const N: usize>(row: &PgRow, name: &str) -> Result<[u8; N], ExposureError> {
    row.try_get::<Vec<u8>, _>(name)?
        .try_into()
        .map_err(|_| ExposureError::Unavailable)
}

fn masks(row: &PgRow) -> Result<Masks, ExposureError> {
    Ok([
        u128::from_le_bytes(fixed(row, "rendered")?),
        u128::from_le_bytes(fixed(row, "viewed")?),
        u128::from_le_bytes(fixed(row, "clicked")?),
    ])
}

impl Page {
    fn read(row: &PgRow) -> Result<Self, ExposureError> {
        let key_id = u32::try_from(row.try_get::<i64, _>("key_id")?)
            .map_err(|_| ExposureError::Unavailable)?;
        Ok(Self {
            witness: Witness {
                key_id,
                digest: fixed(row, "digest")?,
                nonce: fixed(row, "nonce")?,
                issued_ms: row.try_get("issued_ms")?,
                expires_ms: row.try_get("expires_ms")?,
                manifest: row.try_get("manifest")?,
            },
            cards: usize::try_from(row.try_get::<i16, _>("cards")?)
                .map_err(|_| ExposureError::Unavailable)?,
            shard: row.try_get("shard")?,
            pending: row.try_get("pending_count")?,
            ordinal: row.try_get("last_ordinal")?,
            registered: row.try_get("opportunities_applied")?,
            masks: masks(row)?,
            heartbeat_mask: row.try_get("heartbeat_mask")?,
        })
    }

    fn manifest(&self) -> Result<Vec<CardObservation>, ExposureError> {
        let cards =
            manifest::unpack(&self.witness.manifest).map_err(|_| ExposureError::Unavailable)?;
        if cards.len() != self.cards {
            return Err(ExposureError::Unavailable);
        }
        Ok(cards)
    }
}
